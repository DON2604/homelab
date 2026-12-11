use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
};

use axum::{
    Json, Router,
    extract::{Query, State, rejection::QueryRejection},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{AppState, error::AppError};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/logs", get(get_logs))
        .route("/logs/", get(get_logs))
}

#[derive(Deserialize)]
struct LogsQuery {
    limit: Option<usize>,
}

async fn get_logs(
    State(state): State<AppState>,
    query: Result<Query<LogsQuery>, QueryRejection>,
) -> Result<Json<Value>, AppError> {
    let Query(query) = query.map_err(|e| AppError::unprocessable(e.body_text()))?;
    let limit = query.limit.unwrap_or(100);
    let path = state.config.log_path();

    let body = tokio::task::spawn_blocking(move || {
        if !path.exists() {
            return json!({ "logs": [] });
        }
        match read_tail(&path, limit) {
            Ok(bytes) => json!({ "logs": tail_lines(&String::from_utf8_lossy(&bytes), limit) }),
            Err(err) => json!({ "error": err.to_string(), "logs": [] }),
        }
    })
    .await?;
    Ok(Json(body))
}

/// The end of the file, enough to contain its last `limit` lines (the whole
/// file when `limit` is 0), so large logs aren't read in full.
///
/// The read handle is kept open across requests: on Windows, opening a file
/// that changed since its last open can trigger an antivirus scan of the
/// whole file (about 20 ms for a 50 MB log), and every request appends to it.
fn read_tail(path: &Path, limit: usize) -> std::io::Result<Vec<u8>> {
    static HANDLE: Mutex<Option<(PathBuf, File)>> = Mutex::new(None);
    let mut slot = HANDLE.lock().unwrap();
    let file = match &mut *slot {
        Some((open_path, file)) if open_path == path => file,
        slot => &mut slot.insert((path.to_owned(), File::open(path)?)).1,
    };
    let result = read_tail_from(file, limit);
    if result.is_err() {
        *slot = None;
    }
    result
}

fn read_tail_from(file: &mut File, limit: usize) -> std::io::Result<Vec<u8>> {
    const CHUNK: u64 = 64 * 1024;
    let len = file.metadata()?.len();
    if limit == 0 {
        let mut buf = Vec::with_capacity(len as usize);
        file.seek(SeekFrom::Start(0))?;
        file.read_to_end(&mut buf)?;
        return Ok(buf);
    }

    // More than `limit` newlines guarantees `limit` complete lines after
    // the first one, whether or not the file ends with a newline.
    let mut buf = Vec::new();
    let mut start = len;
    let mut newlines = 0;
    while start > 0 && newlines <= limit {
        let read_from = start.saturating_sub(CHUNK);
        let mut chunk = vec![0; (start - read_from) as usize];
        file.seek(SeekFrom::Start(read_from))?;
        file.read_exact(&mut chunk)?;
        newlines += chunk.iter().filter(|&&b| b == b'\n').count();
        chunk.extend_from_slice(&buf);
        buf = chunk;
        start = read_from;
    }
    Ok(buf)
}

/// Last `limit` lines, trimmed. A limit of 0 returns every line, like the
/// Python `lines[-0:]` slice did.
fn tail_lines(text: &str, limit: usize) -> Vec<&str> {
    let lines: Vec<&str> = text.lines().collect();
    let start = if limit == 0 {
        0
    } else {
        lines.len().saturating_sub(limit)
    };
    lines[start..].iter().map(|l| l.trim()).collect()
}

#[cfg(test)]
mod tests {
    use super::{read_tail, tail_lines};

    #[test]
    fn tail_of_large_file_matches_full_read() {
        let path = std::env::temp_dir().join(format!("logs_tail_{}.log", std::process::id()));
        let text: String = (0..20_000).map(|i| format!("line {i}\n")).collect();
        for (content, limit) in [(&text[..], 100), (text.trim_end(), 100), (&text[..], 0), ("x", 5)] {
            std::fs::write(&path, content).unwrap();
            let tail = read_tail(&path, limit).unwrap();
            assert!(limit == 0 || tail.len() < content.len() || content.len() < 64 * 1024);
            assert_eq!(
                tail_lines(&String::from_utf8_lossy(&tail), limit),
                tail_lines(content, limit)
            );
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn returns_trimmed_tail() {
        let text = "a\n b \nc\n";
        assert_eq!(tail_lines(text, 2), ["b", "c"]);
        assert_eq!(tail_lines(text, 10), ["a", "b", "c"]);
        assert_eq!(tail_lines(text, 0), ["a", "b", "c"]);
    }
}
