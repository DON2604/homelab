use std::{
    env, fs,
    path::{Component, Path, PathBuf},
};

use anyhow::Context;

use crate::settings::Settings;

pub const DEFAULT_PORT: u16 = 8000;

#[derive(Clone, Debug)]
pub struct Config {
    /// The camera directories at startup; the admin page can change them
    /// later (see `AppState::camera_dirs`).
    pub camera_dirs: Vec<PathBuf>,
    pub data_dir: PathBuf,
    pub host: String,
    pub port: u16,
    /// Port of the admin page, which only listens on 127.0.0.1.
    pub admin_port: u16,
    /// Open the admin page in a browser on startup.
    pub open_browser: bool,
    /// Run face processing inside the server (otherwise use the `worker` binary).
    pub face_worker: bool,
    /// Explicit ONNX Runtime shared library; otherwise one is installed into
    /// `onnxruntime_dir()`.
    pub ort_dylib_path: Option<PathBuf>,
}

impl Config {
    /// Loads `.env` (if present) and reads configuration from the environment
    /// and `settings.json`, creating the data directories as needed.
    pub fn from_env() -> anyhow::Result<Self> {
        if dotenvy::dotenv().is_err()
            && let Some(dir) = env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf))
        {
            let _ = dotenvy::from_path(dir.join(".env"));
        }

        let data_dir = env::var("DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| default_data_dir());
        let data_dir = normalize(&std::path::absolute(&data_dir)?);
        fs::create_dir_all(&data_dir)
            .with_context(|| format!("creating directory {}", data_dir.display()))?;
        let mut camera_dirs = camera_dirs_from_env();
        if camera_dirs.is_empty() {
            camera_dirs = Settings::load(&data_dir).camera_dirs;
        }
        if camera_dirs.is_empty() {
            camera_dirs.push(default_camera_dir());
        }
        let host = env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let port = match env::var("PORT") {
            Ok(p) => p.parse().context("PORT must be a valid port number")?,
            Err(_) => DEFAULT_PORT,
        };
        let admin_port = match env::var("ADMIN_PORT") {
            Ok(p) => p.parse().context("ADMIN_PORT must be a valid port number")?,
            Err(_) => port.wrapping_add(1),
        };

        let config = Self {
            camera_dirs,
            data_dir,
            host,
            port,
            admin_port,
            open_browser: env_flag("OPEN_BROWSER", true),
            face_worker: env_flag("FACE_WORKER", true),
            ort_dylib_path: env::var("ORT_DYLIB_PATH").ok().map(PathBuf::from),
        };
        for dir in [
            config.data_dir.clone(),
            config.thumbnails_dir(),
            config.embeddings_dir(),
            config.models_dir(),
        ] {
            fs::create_dir_all(&dir)
                .with_context(|| format!("creating directory {}", dir.display()))?;
        }
        Ok(config)
    }

    pub fn thumbnails_dir(&self) -> PathBuf {
        self.data_dir.join("thumbnails")
    }

    pub fn embeddings_dir(&self) -> PathBuf {
        self.data_dir.join("embeddings")
    }

    pub fn models_dir(&self) -> PathBuf {
        self.data_dir.join("models")
    }

    pub fn onnxruntime_dir(&self) -> PathBuf {
        self.data_dir.join("onnxruntime")
    }

    /// Downloaded `cloudflared`/`ngrok` binaries.
    pub fn bin_dir(&self) -> PathBuf {
        self.data_dir.join("bin")
    }

    pub fn db_path(&self) -> PathBuf {
        self.data_dir.join("faces.db")
    }

    pub fn log_path(&self) -> PathBuf {
        self.data_dir.join("app.log")
    }

    /// Resolves a path stored in the database. The Python worker stored paths
    /// like `data\embeddings\1_0.npy`, relative to the directory containing the
    /// data dir, so relative paths are resolved against that parent.
    pub fn resolve_data_path(&self, stored: &str) -> PathBuf {
        let path = Path::new(stored);
        if path.is_absolute() {
            return path.to_path_buf();
        }
        self.data_dir
            .parent()
            .unwrap_or(&self.data_dir)
            .join(path)
    }

    /// The value written to `faces.embedding_path` for a new embedding file,
    /// in the same relative form the Python worker used.
    pub fn embedding_db_path(&self, file_name: &str) -> String {
        let data_name = self
            .data_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "data".to_string());
        Path::new(&data_name)
            .join("embeddings")
            .join(file_name)
            .to_string_lossy()
            .into_owned()
    }
}

/// `false` for `0`, `false`, `no` or `off`; `default` when unset.
fn env_flag(name: &str, default: bool) -> bool {
    env::var(name).map_or(default, |v| {
        !matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off")
    })
}

/// `server/data` when running from a checkout of this repository (shared with
/// the Python server), otherwise `data` next to the executable.
fn default_data_dir() -> PathBuf {
    let repo_data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../server/data");
    if repo_data.is_dir() {
        return repo_data;
    }
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("data")))
        .unwrap_or_else(|| PathBuf::from("data"))
}

/// `CAMERA_DIR`, which may list several folders separated like `PATH`
/// (`;` on Windows, `:` elsewhere). Empty when unset.
pub fn camera_dirs_from_env() -> Vec<PathBuf> {
    env::var_os("CAMERA_DIR")
        .map(|value| env::split_paths(&value).filter(|p| !p.as_os_str().is_empty()).collect())
        .unwrap_or_default()
}

/// The user's Pictures folder.
fn default_camera_dir() -> PathBuf {
    env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|home| PathBuf::from(home).join("Pictures"))
        .unwrap_or_else(|| PathBuf::from("Pictures"))
}

fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(data_dir: &str) -> Config {
        Config {
            camera_dirs: vec![PathBuf::from("cam")],
            data_dir: PathBuf::from(data_dir),
            host: String::new(),
            port: 0,
            admin_port: 0,
            open_browser: false,
            face_worker: false,
            ort_dylib_path: None,
        }
    }

    #[test]
    fn normalizes_parent_components() {
        assert_eq!(
            normalize(Path::new("/a/b/../c/./d")),
            PathBuf::from("/a/c/d")
        );
    }

    #[test]
    fn embedding_paths_round_trip() {
        let c = config("/srv/server/data");
        let stored = c.embedding_db_path("3_1.npy");
        assert_eq!(
            c.resolve_data_path(&stored),
            Path::new("/srv/server/data/embeddings/3_1.npy")
        );
    }
}
