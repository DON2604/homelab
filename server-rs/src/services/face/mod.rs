pub mod cluster;
mod onnx_patch;
pub mod sface;
pub mod worker;
pub mod yunet;

use std::{
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    thread,
};

use anyhow::Context;
use image::DynamicImage;
use ndarray::{Array1, ArrayD};
use ndarray_npy::{read_npy, write_npy};
use ort::{
    environment::Environment,
    session::{Session, builder::GraphOptimizationLevel},
};

use crate::{config::Config, imageio, services::models};
use sface::SFace;
use yunet::YuNet;

/// 8-bit interleaved RGB pixels. The models' channel order (BGR for YuNet,
/// RGB for SFace) is applied when building their input tensors.
pub struct RgbFrame {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

impl RgbFrame {
    pub fn from_dynamic(img: DynamicImage) -> Self {
        let rgb = img.into_rgb8();
        let (width, height) = (rgb.width() as usize, rgb.height() as usize);
        Self {
            width,
            height,
            data: rgb.into_raw(),
        }
    }

    /// Decodes an image file with EXIF orientation applied. Unreadable images
    /// are logged and yield `None`.
    pub fn open(path: &Path) -> Option<Self> {
        match imageio::open_oriented(path) {
            Ok(img) => Some(Self::from_dynamic(img)),
            Err(err) => {
                tracing::warn!("Could not read image {}: {err:#}", path.display());
                None
            }
        }
    }
}

/// A detected face: `bbox` is `[x, y, w, h]`; landmarks are right eye, left
/// eye, nose tip, right and left mouth corners.
#[derive(Clone, Debug)]
pub struct Face {
    pub bbox: [f32; 4],
    pub landmarks: [[f32; 2]; 5],
    pub score: f32,
}

impl Face {
    /// `"x,y,w,h"` with each value truncated to an integer, as stored in
    /// `faces.bbox`.
    pub fn bbox_string(&self) -> String {
        self.bbox
            .iter()
            .map(|v| (*v as i64).to_string())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// Loads ONNX Runtime from an explicit path. Never relies on the default
/// library search, which on Windows can pick up the older
/// `System32\onnxruntime.dll` that ships with the OS.
fn ort_env(config: &Config) -> anyhow::Result<Environment> {
    static ENV: OnceLock<Environment> = OnceLock::new();
    if let Some(env) = ENV.get() {
        return Ok(env.clone());
    }
    let dylib = match &config.ort_dylib_path {
        Some(path) => path.clone(),
        None => models::ensure_onnxruntime(&config.onnxruntime_dir())?,
    };
    let env = ort::init_from(&dylib)
        .with_context(|| format!("loading ONNX Runtime from {}", dylib.display()))?
        .with_name("homelab")
        .with_telemetry(false)
        .build()
        .context("initializing ONNX Runtime")?;
    Ok(ENV.get_or_init(|| env).clone())
}

fn build_session(env: &Environment, model_path: &Path) -> anyhow::Result<Session> {
    // ONNX Runtime defaults to one thread per physical core. On hybrid CPUs
    // that includes efficiency cores, which stall every parallel operator;
    // half the logical cores measured up to 1.7x faster for these models.
    let threads = thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
    let model = onnx_patch::prepare_model(&std::fs::read(model_path)?)?;
    let configure_err = |e: ort::Error<_>| anyhow::anyhow!("configuring ONNX Runtime session: {e}");
    let session = Session::builder(env)?
        .with_optimization_level(GraphOptimizationLevel::All)
        .map_err(configure_err)?
        .with_intra_threads(threads)
        .map_err(configure_err)?
        .commit_from_memory(&model)
        .with_context(|| format!("loading model {}", model_path.display()))?;
    Ok(session)
}

pub struct FaceEngine {
    detector: Mutex<YuNet>,
    recognizer: Mutex<SFace>,
}

impl FaceEngine {
    pub fn load(config: &Config) -> anyhow::Result<Self> {
        let paths = models::ensure_models_exist(&config.models_dir())?;
        let env = ort_env(config)?;
        Ok(Self {
            detector: Mutex::new(YuNet::new(&env, &paths.yunet)?),
            recognizer: Mutex::new(SFace::new(&env, &paths.sface)?),
        })
    }

    /// Faces sorted by descending confidence.
    pub fn detect(&self, img: &RgbFrame) -> anyhow::Result<Vec<Face>> {
        self.detector.lock().unwrap().detect(img)
    }

    /// One embedding per face, in the same order.
    pub fn embed(&self, img: &RgbFrame, faces: &[Face]) -> anyhow::Result<Vec<Vec<f32>>> {
        self.recognizer.lock().unwrap().embed(img, faces)
    }

    /// Detects every face and returns each bbox string with its embedding.
    pub fn analyze(&self, img: &RgbFrame) -> anyhow::Result<Vec<(String, Vec<f32>)>> {
        let faces = self.detect(img)?;
        let embeddings = self.embed(img, &faces)?;
        Ok(faces
            .iter()
            .map(Face::bbox_string)
            .zip(embeddings)
            .collect())
    }
}

/// Loads the face models on first use and keeps them for the process
/// lifetime. A failed load is retried on the next call.
pub struct LazyFaceEngine {
    config: Arc<Config>,
    engine: Mutex<Option<Arc<FaceEngine>>>,
}

impl LazyFaceEngine {
    pub fn new(config: Arc<Config>) -> Self {
        Self {
            config,
            engine: Mutex::new(None),
        }
    }

    pub fn get(&self) -> anyhow::Result<Arc<FaceEngine>> {
        let mut slot = self.engine.lock().unwrap();
        if let Some(engine) = slot.as_ref() {
            return Ok(engine.clone());
        }
        let engine = Arc::new(FaceEngine::load(&self.config)?);
        *slot = Some(engine.clone());
        Ok(engine)
    }
}

/// Cosine similarity, the same measure as `FaceRecognizerSF::match` with
/// `FR_COSINE`.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    let (mut dot, mut na, mut nb) = (0.0f64, 0.0f64, 0.0f64);
    for (x, y) in a.iter().zip(b) {
        let (x, y) = (*x as f64, *y as f64);
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        return 0.0;
    }
    dot / (na.sqrt() * nb.sqrt())
}

/// Reads a float32 `.npy` embedding of any shape as a flat vector.
pub fn read_embedding(path: &Path) -> anyhow::Result<Vec<f32>> {
    let array: ArrayD<f32> = read_npy(path)?;
    Ok(array.iter().copied().collect())
}

pub fn write_embedding(path: &Path, embedding: &[f32]) -> anyhow::Result<()> {
    write_npy(path, &Array1::from_vec(embedding.to_vec()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn npy_round_trip() {
        let path = std::env::temp_dir().join(format!("homelab-emb-{}.npy", std::process::id()));
        let embedding: Vec<f32> = (0..128).map(|i| i as f32 * 0.5 - 3.0).collect();
        write_embedding(&path, &embedding).unwrap();
        assert_eq!(read_embedding(&path).unwrap(), embedding);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn cosine_similarity_basics() {
        assert!((cosine_similarity(&[1.0, 0.0], &[2.0, 0.0]) - 1.0).abs() < 1e-12);
        assert!(cosine_similarity(&[1.0, 0.0], &[0.0, 3.0]).abs() < 1e-12);
        assert!((cosine_similarity(&[1.0, 1.0], &[-1.0, -1.0]) + 1.0).abs() < 1e-12);
    }

    #[test]
    fn bbox_string_truncates() {
        let face = Face {
            bbox: [10.9, 20.2, 30.5, 40.99],
            landmarks: [[0.0; 2]; 5],
            score: 0.9,
        };
        assert_eq!(face.bbox_string(), "10,20,30,40");
    }
}
