//! YuNet face detector, reproducing OpenCV's `FaceDetectorYN` with
//! `score_threshold=0.8`, `nms_threshold=0.3`, `top_k=5000`.

use std::path::Path;

use anyhow::ensure;
use ort::{environment::Environment, session::Session, value::Tensor};

use super::{Face, RgbFrame};

const STRIDES: [usize; 3] = [8, 16, 32];
const PAD_DIVISOR: usize = 32;

pub struct YuNet {
    session: Session,
    score_threshold: f32,
    nms_threshold: f32,
    top_k: usize,
}

impl YuNet {
    pub fn new(env: &Environment, model_path: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            session: super::build_session(env, model_path)?,
            score_threshold: 0.8,
            nms_threshold: 0.3,
            top_k: 5000,
        })
    }

    pub fn detect(&mut self, img: &RgbFrame) -> anyhow::Result<Vec<Face>> {
        if img.width == 0 || img.height == 0 {
            return Ok(Vec::new());
        }
        let pad_w = (img.width - 1) / PAD_DIVISOR * PAD_DIVISOR + PAD_DIVISOR;
        let pad_h = (img.height - 1) / PAD_DIVISOR * PAD_DIVISOR + PAD_DIVISOR;

        // Raw BGR values in NCHW, zero-padded on the right and bottom.
        let plane = pad_w * pad_h;
        let mut input = vec![0f32; 3 * plane];
        for y in 0..img.height {
            let src_row = &img.data[y * img.width * 3..(y + 1) * img.width * 3];
            for (x, px) in src_row.as_chunks::<3>().0.iter().enumerate() {
                let offset = y * pad_w + x;
                input[offset] = px[2] as f32;
                input[plane + offset] = px[1] as f32;
                input[2 * plane + offset] = px[0] as f32;
            }
        }
        let tensor = Tensor::from_array(([1usize, 3, pad_h, pad_w], input))?;
        let outputs = self.session.run(ort::inputs![tensor])?;

        let mut candidates = Vec::new();
        for stride in STRIDES {
            let cols = pad_w / stride;
            let rows = pad_h / stride;
            let n = rows * cols;
            let (_, cls) = outputs[format!("cls_{stride}").as_str()].try_extract_tensor::<f32>()?;
            let (_, obj) = outputs[format!("obj_{stride}").as_str()].try_extract_tensor::<f32>()?;
            let (_, bbox) = outputs[format!("bbox_{stride}").as_str()].try_extract_tensor::<f32>()?;
            let (_, kps) = outputs[format!("kps_{stride}").as_str()].try_extract_tensor::<f32>()?;
            ensure!(
                cls.len() >= n && obj.len() >= n && bbox.len() >= n * 4 && kps.len() >= n * 10,
                "unexpected YuNet output size for stride {stride}"
            );

            let s = stride as f32;
            for r in 0..rows {
                for c in 0..cols {
                    let idx = r * cols + c;
                    let score = (cls[idx].clamp(0.0, 1.0) * obj[idx].clamp(0.0, 1.0)).sqrt();
                    if score < self.score_threshold {
                        continue;
                    }
                    let (cf, rf) = (c as f32, r as f32);
                    let cx = (cf + bbox[idx * 4]) * s;
                    let cy = (rf + bbox[idx * 4 + 1]) * s;
                    let w = bbox[idx * 4 + 2].exp() * s;
                    let h = bbox[idx * 4 + 3].exp() * s;
                    let mut landmarks = [[0f32; 2]; 5];
                    for (n, point) in landmarks.iter_mut().enumerate() {
                        point[0] = (kps[idx * 10 + 2 * n] + cf) * s;
                        point[1] = (kps[idx * 10 + 2 * n + 1] + rf) * s;
                    }
                    candidates.push(Face {
                        bbox: [cx - w / 2.0, cy - h / 2.0, w, h],
                        landmarks,
                        score,
                    });
                }
            }
        }

        Ok(nms(candidates, self.score_threshold, self.nms_threshold, self.top_k))
    }
}

/// Greedy NMS on integer boxes, matching `cv::dnn::NMSBoxes` as called by
/// `FaceDetectorYN`. Returns faces in descending score order.
fn nms(faces: Vec<Face>, score_threshold: f32, nms_threshold: f32, top_k: usize) -> Vec<Face> {
    let rects: Vec<[i32; 4]> = faces
        .iter()
        .map(|f| f.bbox.map(|v| v as i32))
        .collect();

    let mut order: Vec<usize> = (0..faces.len())
        .filter(|&i| faces[i].score > score_threshold)
        .collect();
    order.sort_by(|&a, &b| faces[b].score.total_cmp(&faces[a].score));
    order.truncate(top_k);

    let mut kept: Vec<usize> = Vec::new();
    for idx in order {
        if kept
            .iter()
            .all(|&k| overlap(&rects[idx], &rects[k]) <= nms_threshold)
        {
            kept.push(idx);
            if kept.len() >= top_k {
                break;
            }
        }
    }
    kept.into_iter().map(|i| faces[i].clone()).collect()
}

/// Intersection over union of two `[x, y, w, h]` integer rectangles.
fn overlap(a: &[i32; 4], b: &[i32; 4]) -> f32 {
    let area_a = a[2] as i64 * a[3] as i64;
    let area_b = b[2] as i64 * b[3] as i64;
    if area_a + area_b <= 0 {
        return 1.0;
    }
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    let inter = if x2 > x1 && y2 > y1 {
        (x2 - x1) as i64 * (y2 - y1) as i64
    } else {
        0
    };
    (inter as f64 / (area_a + area_b - inter) as f64) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(bbox: [f32; 4], score: f32) -> Face {
        Face {
            bbox,
            landmarks: [[0.0; 2]; 5],
            score,
        }
    }

    #[test]
    fn nms_keeps_best_of_overlapping_boxes() {
        let faces = vec![
            face([0.0, 0.0, 100.0, 100.0], 0.85),
            face([5.0, 5.0, 100.0, 100.0], 0.95),
            face([300.0, 300.0, 50.0, 50.0], 0.9),
            face([600.0, 600.0, 50.0, 50.0], 0.7),
        ];
        let kept = nms(faces, 0.8, 0.3, 5000);
        let scores: Vec<f32> = kept.iter().map(|f| f.score).collect();
        assert_eq!(scores, [0.95, 0.9]);
    }

    #[test]
    fn overlap_of_disjoint_and_identical_rects() {
        assert_eq!(overlap(&[0, 0, 10, 10], &[20, 20, 10, 10]), 0.0);
        assert_eq!(overlap(&[0, 0, 10, 10], &[0, 0, 10, 10]), 1.0);
    }
}
