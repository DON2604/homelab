//! Admin page for whoever runs the server: LAN address, shared folders and
//! internet access through a tunnel. Served on its own listener bound to
//! 127.0.0.1, so neither the LAN nor a tunnel can reach it.

use std::path::PathBuf;

use axum::{
    Json, Router,
    extract::{Query, Request, State, rejection::JsonRejection},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    AppState, config,
    error::AppError,
    net,
    services::tunnel::{Provider, TunnelStatus},
};

const PAGE: &str = include_str!("admin.html");

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(|| async { Html(PAGE) }))
        .route("/api/status", get(status))
        .route("/api/qr", get(qr_code))
        .route("/api/camera-dirs", post(set_camera_dirs))
        .route("/api/tunnel/start", post(start_tunnel))
        .route("/api/tunnel/stop", post(stop_tunnel))
        .layer(middleware::from_fn(local_only))
        .with_state(state)
}

/// Rejects requests whose `Host` or `Origin` isn't local, so other websites
/// open in the browser can't use the API (via DNS rebinding or cross-site
/// requests).
async fn local_only(req: Request, next: Next) -> Response {
    if !is_local_request(&req) {
        return (StatusCode::FORBIDDEN, "The admin page only accepts local requests").into_response();
    }
    next.run(req).await
}

fn is_local_request(req: &Request) -> bool {
    let is_local = |value: &str| {
        let host = value.split("://").last().unwrap_or(value);
        let host = host.rsplit_once(':').map_or(host, |(h, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) { h } else { host }
        });
        matches!(host, "127.0.0.1" | "localhost" | "[::1]")
    };
    let header_local = |name| req.headers().get(name).map(|v| v.to_str().is_ok_and(is_local));
    header_local(header::HOST) == Some(true) && header_local(header::ORIGIN) != Some(false)
}

#[derive(Serialize)]
struct Folder {
    path: PathBuf,
    exists: bool,
}

#[derive(Serialize)]
struct Status {
    version: &'static str,
    local_url: String,
    lan_url: Option<String>,
    camera_dirs: Vec<Folder>,
    camera_dirs_locked: bool,
    face_worker: bool,
    tunnel: TunnelStatus,
    tunnel_settings: Value,
}

async fn status(State(state): State<AppState>) -> Json<Status> {
    let port = state.config.port;
    let lan_url = (state.config.host != "127.0.0.1" && state.config.host != "localhost")
        .then(net::lan_ip)
        .flatten()
        .map(|ip| format!("http://{ip}:{port}"));
    let camera_dirs = state
        .camera_dirs()
        .into_iter()
        .map(|path| Folder { exists: path.is_dir(), path })
        .collect();
    let tunnel_settings = {
        let settings = state.settings.lock().unwrap();
        let t = &settings.tunnel;
        json!({
            "provider": t.provider,
            "autostart": t.autostart,
            "cloudflare_hostname": t.cloudflare_hostname,
            "ngrok_domain": t.ngrok_domain,
            "has_cloudflare_token": !t.cloudflare_token.is_empty(),
            "has_ngrok_token": !t.ngrok_token.is_empty(),
        })
    };
    Json(Status {
        version: env!("CARGO_PKG_VERSION"),
        local_url: format!("http://127.0.0.1:{port}"),
        lan_url,
        camera_dirs,
        camera_dirs_locked: !config::camera_dirs_from_env().is_empty(),
        face_worker: state.config.face_worker,
        tunnel: state.tunnel.status(),
        tunnel_settings,
    })
}

#[derive(Deserialize)]
struct QrQuery {
    text: String,
}

/// `text` as a QR code (SVG), for the app to scan instead of typing the address.
async fn qr_code(Query(query): Query<QrQuery>) -> Result<Response, AppError> {
    use qrcode::{EcLevel, QrCode, render::svg};

    if query.text.is_empty() || query.text.len() > 300 {
        return Err(AppError::bad_request("text must be 1 to 300 characters"));
    }
    let code = QrCode::with_error_correction_level(query.text.as_bytes(), EcLevel::M)
        .map_err(|e| AppError::bad_request(e.to_string()))?;
    let image = code
        .render::<svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Ok(([(header::CONTENT_TYPE, "image/svg+xml")], image).into_response())
}

#[derive(Deserialize)]
struct CameraDirsRequest {
    paths: Vec<String>,
}

/// Replaces the list of shared folders. Folders that already were shared may
/// be kept even if they're currently missing (e.g. an unplugged drive); new
/// ones must exist.
async fn set_camera_dirs(
    State(state): State<AppState>,
    payload: Result<Json<CameraDirsRequest>, JsonRejection>,
) -> Result<Json<Value>, AppError> {
    let Json(CameraDirsRequest { paths }) = payload.map_err(|e| AppError::unprocessable(e.body_text()))?;
    if !config::camera_dirs_from_env().is_empty() {
        return Err(AppError::bad_request(
            "CAMERA_DIR is set in the environment or .env file; change it there",
        ));
    }
    let current = state.camera_dirs();
    let mut dirs: Vec<PathBuf> = Vec::new();
    for raw in &paths {
        let path = PathBuf::from(raw.trim().trim_matches('"'));
        if path.as_os_str().is_empty() || dirs.contains(&path) {
            continue;
        }
        if !path.is_dir() && !current.contains(&path) {
            return Err(AppError::bad_request(format!("{} is not a folder", path.display())));
        }
        dirs.push(path);
    }
    if dirs.is_empty() {
        return Err(AppError::bad_request("Share at least one folder"));
    }
    {
        let mut settings = state.settings.lock().unwrap();
        settings.camera_dirs = dirs.clone();
        settings.save(&state.config.data_dir)?;
    }
    tracing::info!(
        "Shared folders changed to {}",
        dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join("; ")
    );
    *state.camera_dirs.write().unwrap() = dirs;
    state.background.wake();
    Ok(Json(json!({ "message": "Saved" })))
}

#[derive(Deserialize)]
struct StartTunnelRequest {
    provider: Provider,
    /// Empty keeps the saved token.
    #[serde(default)]
    token: String,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    autostart: bool,
}

async fn start_tunnel(
    State(state): State<AppState>,
    payload: Result<Json<StartTunnelRequest>, JsonRejection>,
) -> Result<Json<Value>, AppError> {
    let Json(req) = payload.map_err(|e| AppError::unprocessable(e.body_text()))?;
    let options = {
        let mut settings = state.settings.lock().unwrap();
        let t = &mut settings.tunnel;
        let token = req.token.trim().to_string();
        let domain = req.domain.trim().to_string();
        match req.provider {
            Provider::CloudflareQuick => {}
            Provider::Cloudflare => {
                if !token.is_empty() {
                    t.cloudflare_token = token;
                }
                t.cloudflare_hostname = domain;
            }
            Provider::Ngrok => {
                if !token.is_empty() {
                    t.ngrok_token = token;
                }
                t.ngrok_domain = domain;
            }
        }
        t.provider = Some(req.provider);
        t.autostart = req.autostart;
        let options = t.options(req.provider);
        settings.save(&state.config.data_dir)?;
        options
    };
    if req.provider != Provider::CloudflareQuick && options.token.is_empty() {
        return Err(AppError::bad_request("Enter a token first"));
    }
    state.tunnel.start(req.provider, options);
    Ok(Json(json!({ "message": "Starting" })))
}

async fn stop_tunnel(State(state): State<AppState>) -> Result<Json<Value>, AppError> {
    state.tunnel.stop();
    let mut settings = state.settings.lock().unwrap();
    settings.tunnel.autostart = false;
    settings.save(&state.config.data_dir)?;
    Ok(Json(json!({ "message": "Stopped" })))
}
