//! Prints how long each face pipeline stage takes over the given images.
//!
//! Usage: cargo run --release --example face_profile -- <image>...

use std::time::Instant;

use homelab_server::{
    config::Config,
    imageio,
    services::face::{FaceEngine, RgbFrame},
};

fn main() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let engine = FaceEngine::load(&config)?;
    let (mut td, mut tc, mut tdet, mut temb, mut nf) = (0.0, 0.0, 0.0, 0.0, 0);
    for path in std::env::args().skip(1) {
        let t0 = Instant::now();
        let img = imageio::open_oriented(path.as_ref())?;
        let t1 = Instant::now();
        let frame = RgbFrame::from_dynamic(img);
        let t2 = Instant::now();
        let faces = engine.detect(&frame)?;
        let t3 = Instant::now();
        engine.embed(&frame, &faces)?;
        let t4 = Instant::now();
        td += (t1 - t0).as_secs_f64();
        tc += (t2 - t1).as_secs_f64();
        tdet += (t3 - t2).as_secs_f64();
        temb += (t4 - t3).as_secs_f64();
        nf += faces.len();
    }
    println!("decode {td:.2}s  to_rgb {tc:.2}s  detect {tdet:.2}s  embed {temb:.2}s ({nf} faces)");
    Ok(())
}
