use std::path::PathBuf;

use axum::{
    Json, Router,
    body::Body,
    extract::{Path as UrlPath, Query, Request, State, rejection::QueryRejection},
    http::header,
    response::{IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::{
    AppState,
    error::AppError,
    media_types::{MediaType, media_type},
    services::{
        scanner::{self, MediaListing},
        thumbnail::{self, Thumbnail},
    },
};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/media", get(list_media))
        .route("/media/", get(list_media))
        .route("/media/{filename}/thumbnail", get(media_thumbnail))
        .route("/media/{filename}/full", get(media_full))
        .route("/media/{filename}/stream", get(stream_video))
}

#[derive(Deserialize)]
struct ListQuery {
    skip: Option<i64>,
    limit: Option<i64>,
    filter_type: Option<String>,
}

async fn list_media(
    State(state): State<AppState>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Json<MediaListing>, AppError> {
    let Query(query) = query.map_err(|e| AppError::unprocessable(e.body_text()))?;
    let skip = query.skip.unwrap_or(0);
    if skip < 0 {
        return Err(AppError::unprocessable("skip must be greater than or equal to 0"));
    }
    let limit = query.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(AppError::unprocessable("limit must be between 1 and 100"));
    }

    let camera_dirs = state.camera_dirs();
    let listing = tokio::task::spawn_blocking(move || {
        scanner::list_media(
            &camera_dirs,
            skip as usize,
            limit as usize,
            query.filter_type.as_deref(),
        )
    })
    .await?;
    Ok(Json(listing))
}

async fn media_thumbnail(
    State(state): State<AppState>,
    UrlPath(filename): UrlPath<String>,
    req: Request,
) -> Result<Response, AppError> {
    tracing::info!("Thumbnail requested for {filename}");
    let source = existing_media_path(&state.camera_dirs(), &filename, "Thumbnail")?;
    if !matches!(media_type(&filename), MediaType::Image | MediaType::Video) {
        return Err(AppError::not_found("No thumbnail for this file type"));
    }

    let cache_dir = state.config.thumbnails_dir();
    let thumb = tokio::task::spawn_blocking(move || {
        thumbnail::get_thumbnail(&cache_dir, &source, &filename)
    })
    .await?;
    match thumb {
        Some(Thumbnail::Cached(path)) => serve(ServeFile::new_with_mime(path, &mime::IMAGE_JPEG), req).await,
        Some(Thumbnail::Fresh(jpeg)) => {
            Ok(([(header::CONTENT_TYPE, mime::IMAGE_JPEG.as_ref())], jpeg).into_response())
        }
        None => Err(AppError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "Could not generate thumbnail",
        )),
    }
}

async fn media_full(
    State(state): State<AppState>,
    UrlPath(filename): UrlPath<String>,
    req: Request,
) -> Result<Response, AppError> {
    tracing::info!("Full media requested for {filename}");
    let path = existing_media_path(&state.camera_dirs(), &filename, "Full media")?;
    serve(ServeFile::new(path), req).await
}

async fn stream_video(
    State(state): State<AppState>,
    UrlPath(filename): UrlPath<String>,
    req: Request,
) -> Result<Response, AppError> {
    tracing::info!("Video stream requested for {filename}");
    let path = existing_media_path(&state.camera_dirs(), &filename, "Video stream")?;
    if media_type(&filename) != MediaType::Video {
        tracing::warn!("Video stream failed: NOT a video file {filename}");
        return Err(AppError::bad_request("Not a video file"));
    }
    let video_mp4: mime::Mime = "video/mp4".parse().expect("valid mime");
    serve(ServeFile::new_with_mime(path, &video_mp4), req).await
}

/// `ServeFile` handles `Range`, `If-Modified-Since` and `HEAD` for us.
async fn serve(service: ServeFile, req: Request) -> Result<Response, AppError> {
    let response = service.oneshot(req).await?;
    Ok(response.map(Body::new).into_response())
}

/// Resolves a single filename inside the camera directories, rejecting
/// anything that could escape them, and 404s if the file does not exist.
fn existing_media_path(camera_dirs: &[PathBuf], filename: &str, action: &str) -> Result<PathBuf, AppError> {
    if !is_plain_filename(filename) {
        tracing::warn!("{action} failed: invalid filename {filename:?}");
        return Err(AppError::bad_request("Invalid filename"));
    }
    scanner::find_media(camera_dirs, filename).ok_or_else(|| {
        tracing::warn!("{action} failed: file not found {filename}");
        AppError::not_found("File not found")
    })
}

fn is_plain_filename(filename: &str) -> bool {
    !filename.is_empty()
        && filename != "."
        && filename != ".."
        && !filename.contains(['/', '\\', ':', '\0'])
}

#[cfg(test)]
mod tests {
    use super::is_plain_filename;

    #[test]
    fn rejects_path_traversal() {
        assert!(is_plain_filename("IMG_20240101.jpg"));
        assert!(is_plain_filename("my video.mp4"));
        assert!(!is_plain_filename(".."));
        assert!(!is_plain_filename("../secret.txt"));
        assert!(!is_plain_filename("..\\secret.txt"));
        assert!(!is_plain_filename("C:secret.txt"));
        assert!(!is_plain_filename(""));
    }
}
