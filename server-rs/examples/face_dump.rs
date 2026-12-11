//! Prints the Rust face pipeline's output for each image as JSON, for
//! comparison against OpenCV (see `tools/parity_check.py`).
//!
//! Usage: cargo run --release --example face_dump -- <image>...

use homelab_server::{
    config::Config,
    imageio,
    services::face::{FaceEngine, RgbFrame},
};
use serde_json::json;

fn main() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let engine = FaceEngine::load(&config)?;

    let mut results = Vec::new();
    for path in std::env::args().skip(1) {
        let img = RgbFrame::from_dynamic(imageio::open_oriented(path.as_ref())?);
        let detected = engine.detect(&img)?;
        let embeddings = engine.embed(&img, &detected)?;
        let faces: Vec<_> = detected
            .iter()
            .zip(embeddings)
            .map(|(face, embedding)| {
                json!({
                    "bbox": face.bbox,
                    "landmarks": face.landmarks,
                    "score": face.score,
                    "embedding": embedding,
                })
            })
            .collect();
        results.push(json!({ "path": path, "faces": faces }));
    }
    println!("{}", serde_json::to_string(&results)?);
    Ok(())
}
