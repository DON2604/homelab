//! Standalone face-processing worker, for running face processing apart from
//! the server (start the server with `FACE_WORKER=0` then). Runs hourly; pass
//! `--once` to run a single pass and exit.

use std::{thread, time::Duration};

use anyhow::Context;
use homelab_server::{
    config::Config,
    db::Db,
    logging,
    services::face::{FaceEngine, worker},
};

const INTERVAL: Duration = Duration::from_secs(3600);

fn main() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let _log_guard = logging::init(&config.log_path())?;
    let once = std::env::args().any(|arg| arg == "--once");

    let db = Db::new(config.db_path());
    db.init().context("initializing database")?;
    let engine = FaceEngine::load(&config).context("loading face models")?;

    tracing::info!("Face Processing Worker Started.");
    loop {
        tracing::info!("Starting task...");
        if let Err(err) = worker::run_task(&config, &config.camera_dirs, &db, &engine) {
            tracing::error!("Worker task failed: {err:#}");
        }
        if once {
            return Ok(());
        }
        tracing::info!("Task completed. Sleeping for 1 hour...");
        thread::sleep(INTERVAL);
    }
}
