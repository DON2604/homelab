//! Settings changed from the admin page, persisted as `DATA_DIR/settings.json`.
//! Environment variables still take precedence where both exist.

use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::services::tunnel::{Provider, TunnelOptions};

const FILE_NAME: &str = "settings.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub camera_dirs: Vec<PathBuf>,
    /// Single folder saved by earlier versions; moved into `camera_dirs` on load.
    #[serde(skip_serializing)]
    camera_dir: Option<PathBuf>,
    pub tunnel: TunnelSettings,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TunnelSettings {
    /// The provider last started from the admin page.
    pub provider: Option<Provider>,
    /// Start the tunnel when the server starts.
    pub autostart: bool,
    pub cloudflare_token: String,
    /// Public hostname routed to this server in the Cloudflare dashboard.
    pub cloudflare_hostname: String,
    pub ngrok_token: String,
    /// Optional static ngrok domain, e.g. `example.ngrok-free.app`.
    pub ngrok_domain: String,
}

impl TunnelSettings {
    pub fn options(&self, provider: Provider) -> TunnelOptions {
        match provider {
            Provider::CloudflareQuick => TunnelOptions::default(),
            Provider::Cloudflare => TunnelOptions {
                token: self.cloudflare_token.clone(),
                domain: self.cloudflare_hostname.clone(),
            },
            Provider::Ngrok => TunnelOptions {
                token: self.ngrok_token.clone(),
                domain: self.ngrok_domain.clone(),
            },
        }
    }
}

impl Settings {
    /// Missing or unreadable settings fall back to defaults.
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILE_NAME);
        let mut settings: Self = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|err| {
                tracing::warn!("Ignoring invalid {}: {err}", path.display());
                Self::default()
            }),
            Err(_) => Self::default(),
        };
        if let Some(dir) = settings.camera_dir.take()
            && settings.camera_dirs.is_empty()
        {
            settings.camera_dirs.push(dir);
        }
        settings
    }

    pub fn save(&self, data_dir: &Path) -> anyhow::Result<()> {
        let path = data_dir.join(FILE_NAME);
        let tmp = data_dir.join(format!("{FILE_NAME}.tmp"));
        fs::write(&tmp, serde_json::to_vec_pretty(self)?)
            .and_then(|()| fs::rename(&tmp, &path))
            .with_context(|| format!("saving {}", path.display()))
    }
}
