pub mod config;
pub mod db;
pub mod error;
pub mod imageio;
pub mod logging;
pub mod media_types;
pub mod net;
pub mod routes;
pub mod services;
pub mod settings;

use std::{
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};

use config::Config;
use db::Db;
use services::{background::Background, face::LazyFaceEngine, tunnel::TunnelManager};
use settings::Settings;

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<Config>,
    pub db: Db,
    pub faces: Arc<LazyFaceEngine>,
    /// Changeable from the admin page.
    pub camera_dirs: Arc<RwLock<Vec<PathBuf>>>,
    pub settings: Arc<Mutex<Settings>>,
    pub tunnel: Arc<TunnelManager>,
    pub background: Arc<Background>,
}

impl AppState {
    pub fn camera_dirs(&self) -> Vec<PathBuf> {
        self.camera_dirs.read().unwrap().clone()
    }
}
