pub mod admin;
pub mod faces;
pub mod logs;
pub mod media;

use std::net::SocketAddr;

use axum::{
    Json, Router,
    extract::{ConnectInfo, Request},
    middleware::{self, Next},
    response::Response,
    routing::get,
};
use serde_json::{Value, json};
use tower_http::cors::CorsLayer;

use crate::AppState;

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(health_check))
        .merge(media::router())
        .merge(logs::router())
        .merge(faces::router())
        .layer(middleware::from_fn(access_log))
        .layer(CorsLayer::very_permissive())
        .with_state(state)
}

async fn health_check() -> Json<Value> {
    Json(json!({ "status": "ok", "message": "Media API is running" }))
}

async fn access_log(req: Request, next: Next) -> Response {
    let client = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.to_string())
        .unwrap_or_else(|| "-".to_string());
    let line = format!(
        "{client} - \"{} {} {:?}\"",
        req.method(),
        req.uri()
            .path_and_query()
            .map(|pq| pq.as_str())
            .unwrap_or("/"),
        req.version(),
    );
    let response = next.run(req).await;
    tracing::info!(target: "access", "{line} {}", response.status().as_u16());
    response
}
