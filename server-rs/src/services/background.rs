//! Work the server does outside of requests: generating missing thumbnails
//! and face processing. Runs at startup, hourly, and whenever `wake` is called
//! (e.g. after the camera directories change).

use std::{
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};

use crate::{
    AppState,
    services::{face::worker, thumbnail},
};

const INTERVAL: Duration = Duration::from_secs(3600);

pub struct Background {
    wake: Sender<()>,
}

impl Background {
    pub fn new() -> (Self, Receiver<()>) {
        let (wake, receiver) = mpsc::channel();
        (Self { wake }, receiver)
    }

    /// Runs a pass as soon as the current one (if any) finishes.
    pub fn wake(&self) {
        let _ = self.wake.send(());
    }
}

pub fn spawn(state: AppState, wake: Receiver<()>) {
    let spawned = thread::Builder::new()
        .name("background".into())
        .spawn(move || {
            loop {
                let camera_dirs = state.camera_dirs();
                thumbnail::warm_cache(&camera_dirs, &state.config.thumbnails_dir());
                if state.config.face_worker {
                    match state.faces.get() {
                        Ok(engine) => {
                            if let Err(err) = worker::run_task(&state.config, &camera_dirs, &state.db, &engine) {
                                tracing::error!("Face processing failed: {err:#}");
                            }
                        }
                        Err(err) => tracing::warn!("Face processing skipped, models unavailable: {err:#}"),
                    }
                }
                match wake.recv_timeout(INTERVAL) {
                    Ok(()) => while wake.try_recv().is_ok() {},
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    if let Err(err) = spawned {
        tracing::error!("Could not start background work: {err}");
    }
}
