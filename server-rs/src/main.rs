use std::{
    net::SocketAddr,
    sync::{Arc, Mutex, RwLock},
};

use anyhow::Context;
use homelab_server::{
    AppState,
    config::Config,
    db::Db,
    logging, net, routes,
    services::{background, face::LazyFaceEngine, tunnel::TunnelManager},
    settings::Settings,
};
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let config = Config::from_env()?;
    let _log_guard = logging::init(&config.log_path())?;

    let db = Db::new(config.db_path());
    db.init().context("initializing database")?;

    let config = Arc::new(config);
    let settings = Settings::load(&config.data_dir);
    let (background, wake) = background::Background::new();
    let state = AppState {
        db,
        faces: Arc::new(LazyFaceEngine::new(config.clone())),
        camera_dirs: Arc::new(RwLock::new(config.camera_dirs.clone())),
        settings: Arc::new(Mutex::new(settings.clone())),
        tunnel: TunnelManager::new(config.bin_dir(), config.port),
        background: Arc::new(background),
        config: config.clone(),
    };
    {
        let faces = state.faces.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = faces.get() {
                tracing::warn!("Face models unavailable, /faces/search will fail: {err:#}");
            }
        });
    }

    let addr = format!("{}:{}", config.host, config.port);
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("binding {addr} (is the server already running?)"))?;
    let admin_url = format!("http://127.0.0.1:{}", config.admin_port);
    let admin_listener = match TcpListener::bind(("127.0.0.1", config.admin_port)).await {
        Ok(listener) => Some(listener),
        Err(err) => {
            tracing::warn!("Admin page unavailable, could not bind port {}: {err}", config.admin_port);
            None
        }
    };

    tracing::info!(
        "Media API listening on http://{addr} (camera dirs: {}, data dir: {})",
        state.camera_dirs().iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join("; "),
        config.data_dir.display()
    );
    let lan_ip = (config.host != "127.0.0.1" && config.host != "localhost")
        .then(net::lan_ip)
        .flatten();
    match lan_ip {
        Some(ip) => tracing::info!("Devices on your network can connect to http://{ip}:{}", config.port),
        None => tracing::info!("This computer: http://127.0.0.1:{}", config.port),
    }

    background::spawn(state.clone(), wake);
    if settings.tunnel.autostart
        && let Some(provider) = settings.tunnel.provider
    {
        state.tunnel.start(provider, settings.tunnel.options(provider));
    }

    if let Some(admin_listener) = admin_listener {
        tracing::info!("Admin page (internet access, shared folders): {admin_url}");
        let admin = routes::admin::router(state.clone());
        tokio::spawn(async move {
            if let Err(err) = axum::serve(admin_listener, admin).await {
                tracing::error!("Admin page stopped: {err}");
            }
        });
        if config.open_browser {
            open_browser(&admin_url);
        }
    }

    let tunnel = state.tunnel.clone();
    axum::serve(
        listener,
        routes::router(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    tunnel.stop();
    Ok(())
}

/// Best effort; does nothing on machines without a desktop.
fn open_browser(url: &str) {
    let mut cmd = if cfg!(windows) {
        let mut cmd = std::process::Command::new("cmd");
        cmd.args(["/C", "start", "", url]);
        cmd
    } else if cfg!(target_os = "macos") {
        let mut cmd = std::process::Command::new("open");
        cmd.arg(url);
        cmd
    } else {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(url);
        cmd
    };
    let _ = cmd
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}
