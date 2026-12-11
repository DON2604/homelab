use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Multipart, Path, State, rejection::JsonRejection},
    routing::{get, post, put},
};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    AppState,
    error::AppError,
    imageio,
    services::face::{self, RgbFrame},
};

const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;
const MATCH_THRESHOLD: f64 = 0.5;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/faces/persons", get(list_persons))
        .route("/faces/person/{person_id}", get(get_person_images))
        .route("/faces/person/{person_id}/name", put(update_person_name))
        .route(
            "/faces/search",
            post(search_face).layer(DefaultBodyLimit::max(MAX_UPLOAD_BYTES)),
        )
}

#[derive(Serialize)]
struct Person {
    id: i64,
    name: String,
    face_count: i64,
}

#[derive(Serialize)]
struct PersonImage {
    file_path: String,
    bbox: String,
}

#[derive(Deserialize)]
struct PersonUpdate {
    name: String,
}

async fn list_persons(State(state): State<AppState>) -> Result<Json<Vec<Person>>, AppError> {
    let persons = state
        .db
        .call(|conn| {
            conn.prepare(
                "SELECT p.id, p.name, COUNT(f.id) as face_count
                 FROM persons p
                 LEFT JOIN faces f ON p.id = f.person_id
                 GROUP BY p.id",
            )?
            .query_map([], |row| {
                Ok(Person {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    face_count: row.get(2)?,
                })
            })?
            .collect()
        })
        .await?;
    Ok(Json(persons))
}

async fn get_person_images(
    State(state): State<AppState>,
    Path(person_id): Path<i64>,
) -> Result<Json<Vec<PersonImage>>, AppError> {
    let images = state
        .db
        .call(move |conn| {
            conn.prepare(
                "SELECT i.file_path, f.bbox
                 FROM faces f
                 JOIN images i ON f.image_id = i.id
                 WHERE f.person_id = ?",
            )?
            .query_map([person_id], |row| {
                Ok(PersonImage {
                    file_path: row.get(0)?,
                    bbox: row.get(1)?,
                })
            })?
            .collect()
        })
        .await?;
    Ok(Json(images))
}

async fn update_person_name(
    State(state): State<AppState>,
    Path(person_id): Path<i64>,
    payload: Result<Json<PersonUpdate>, JsonRejection>,
) -> Result<Json<Value>, AppError> {
    let Json(payload) = payload.map_err(|e| AppError::unprocessable(e.body_text()))?;
    let updated = state
        .db
        .call(move |conn| {
            let exists = conn
                .query_row("SELECT id FROM persons WHERE id = ?", [person_id], |_| Ok(()))
                .optional()?
                .is_some();
            if exists {
                conn.execute(
                    "UPDATE persons SET name = ? WHERE id = ?",
                    params![payload.name, person_id],
                )?;
            }
            Ok(exists)
        })
        .await?;
    if !updated {
        return Err(AppError::not_found("Person not found"));
    }
    Ok(Json(json!({ "message": "Name updated successfully" })))
}

async fn search_face(
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<Json<Value>, AppError> {
    let mut contents = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|e| AppError::bad_request(e.body_text()))?
    {
        if field.name() == Some("file") {
            contents = Some(
                field
                    .bytes()
                    .await
                    .map_err(|e| AppError::bad_request(e.body_text()))?,
            );
            break;
        }
    }
    let contents = contents.ok_or_else(|| AppError::unprocessable("Field 'file' is required"))?;

    tokio::task::spawn_blocking(move || -> Result<Json<Value>, AppError> {
        let img = imageio::decode_bytes_oriented(&contents)
            .map_err(|_| AppError::bad_request("Invalid image file"))?;
        let frame = RgbFrame::from_dynamic(img);

        let engine = state.faces.get()?;
        let faces = engine.detect(&frame)?;
        let Some(first) = faces.first() else {
            return Err(AppError::bad_request("No face detected in the image"));
        };
        let target = engine
            .embed(&frame, std::slice::from_ref(first))?
            .swap_remove(0);

        let rows: Vec<(Option<i64>, String)> = {
            let conn = state.db.open()?;
            let mut stmt = conn.prepare("SELECT id, person_id, embedding_path FROM faces")?;
            stmt.query_map([], |row| Ok((row.get(1)?, row.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?
        };

        let mut best: Option<Option<i64>> = None;
        let mut highest = -1.0f64;
        for (person_id, stored_path) in rows {
            let path = state.config.resolve_data_path(&stored_path);
            if !path.exists() {
                continue;
            }
            let embedding = match face::read_embedding(&path) {
                Ok(e) => e,
                Err(err) => {
                    tracing::warn!("Skipping unreadable embedding {}: {err:#}", path.display());
                    continue;
                }
            };
            let sim = face::cosine_similarity(&target, &embedding);
            if sim > highest {
                highest = sim;
                best = Some(person_id);
            }
        }

        Ok(Json(match best {
            Some(person_id) if highest > MATCH_THRESHOLD => {
                json!({ "person_id": person_id, "similarity": highest })
            }
            _ => json!({ "message": "No matching face found", "similarity": highest }),
        }))
    })
    .await?
}
