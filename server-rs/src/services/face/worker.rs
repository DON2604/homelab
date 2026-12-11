//! One face-processing pass: scans the camera directories for photos, detects
//! faces and stores embeddings, then re-clusters faces into persons. Used by
//! the server's background thread and by the standalone `worker` binary.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Instant,
};

use rusqlite::params;
use walkdir::WalkDir;

use super::{FaceEngine, RgbFrame, cluster};
use crate::{config::Config, db::Db, media_types::extension};

const ALLOWED_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png"];

pub fn run_task(config: &Config, camera_dirs: &[PathBuf], db: &Db, engine: &FaceEngine) -> anyhow::Result<()> {
    let start = Instant::now();
    for camera_dir in camera_dirs {
        scan_directory(camera_dir, db)?;
    }
    let scanned = Instant::now();
    let added = process_new_images(config, db, engine)?;
    let processed = Instant::now();
    if added {
        cluster::update_clusters(db, config)?;
    }
    tracing::info!(
        "Task timings: scan {:.2}s, process {:.2}s, cluster {:.2}s",
        (scanned - start).as_secs_f64(),
        (processed - scanned).as_secs_f64(),
        processed.elapsed().as_secs_f64(),
    );
    Ok(())
}

fn scan_directory(camera_dir: &Path, db: &Db) -> anyhow::Result<()> {
    tracing::info!("Scanning directory {}...", camera_dir.display());
    if !camera_dir.exists() {
        tracing::warn!("Camera dir {} does not exist.", camera_dir.display());
        return Ok(());
    }

    let mut conn = db.open()?;
    let tx = conn.transaction()?;
    let mut scanned = 0usize;
    {
        let mut insert = tx.prepare(
            "INSERT INTO images (file_path, processed) VALUES (?, 0) ON CONFLICT(file_path) DO NOTHING",
        )?;
        for entry in WalkDir::new(camera_dir) {
            let entry = match entry {
                Ok(entry) => entry,
                Err(err) => {
                    tracing::warn!("Skipping unreadable path while scanning: {err}");
                    continue;
                }
            };
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !extension(&name).is_some_and(|ext| ALLOWED_EXTENSIONS.contains(&ext.as_str())) {
                continue;
            }
            insert.execute([entry.path().to_string_lossy()])?;
            scanned += 1;
            if scanned.is_multiple_of(500) {
                tracing::info!("Still scanning... found {scanned} images so far...");
            }
        }
    }
    tx.commit()?;
    tracing::info!("Finished scanning. Total images found: {scanned}");
    Ok(())
}

/// Processes every unprocessed image. Returns whether any face was added.
fn process_new_images(config: &Config, db: &Db, engine: &FaceEngine) -> anyhow::Result<bool> {
    let mut conn = db.open()?;
    let unprocessed: Vec<(i64, String)> = conn
        .prepare("SELECT id, file_path FROM images WHERE processed = 0")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    if unprocessed.is_empty() {
        tracing::info!("No new images to process.");
        return Ok(false);
    }

    let total = unprocessed.len();
    tracing::info!("Found {total} unprocessed images.");
    let embeddings_dir = config.embeddings_dir();
    let mut new_faces_added = false;

    // Decoding runs one or two images ahead of inference.
    let (frame_tx, frames) = mpsc::sync_channel(2);
    thread::scope(|scope| {
        scope.spawn(move || {
            for (image_id, file_path) in unprocessed {
                let frame = RgbFrame::open(Path::new(&file_path));
                if frame_tx.send((image_id, file_path, frame)).is_err() {
                    break;
                }
            }
        });

        for (idx, (image_id, file_path, frame)) in frames.into_iter().enumerate() {
            let idx = idx + 1;
            if idx.is_multiple_of(10) || idx == 1 || idx == total {
                tracing::info!("Processing image [{idx}/{total}] - {file_path}");
            }

            let result = (|| -> anyhow::Result<bool> {
                let faces = match frame {
                    Some(frame) => engine.analyze(&frame)?,
                    None => Vec::new(),
                };
                let tx = conn.transaction()?;
                for (i, (bbox, embedding)) in faces.iter().enumerate() {
                    let file_name = format!("{image_id}_{i}.npy");
                    super::write_embedding(&embeddings_dir.join(&file_name), embedding)?;
                    tx.execute(
                        "INSERT INTO faces (image_id, bbox, embedding_path) VALUES (?, ?, ?)",
                        params![image_id, bbox, config.embedding_db_path(&file_name)],
                    )?;
                }
                tx.execute("UPDATE images SET processed = 1 WHERE id = ?", [image_id])?;
                tx.commit()?;
                Ok(!faces.is_empty())
            })();

            match result {
                Ok(added) => new_faces_added |= added,
                Err(err) => tracing::error!("Error processing {file_path}: {err:#}"),
            }
        }
    });
    Ok(new_faces_added)
}
