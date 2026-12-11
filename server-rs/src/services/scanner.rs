use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::Serialize;

use crate::media_types::{MediaType, media_type};

#[derive(Debug, Serialize)]
pub struct MediaFile {
    pub filename: String,
    #[serde(rename = "type")]
    pub media_type: MediaType,
    pub size: u64,
    pub mtime: f64,
    #[serde(skip)]
    pub path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct MediaListing {
    pub data: Vec<MediaFile>,
    pub total: usize,
    pub skip: usize,
    pub limit: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl MediaListing {
    fn error(skip: usize, limit: usize, message: impl Into<String>) -> Self {
        Self {
            data: Vec::new(),
            total: 0,
            skip,
            limit,
            error: Some(message.into()),
        }
    }
}

/// Lists supported media files directly inside the camera directories, newest
/// first, filtered by type (`"image"`/`"video"`/`"document"`; photos and
/// videos when `None`), then paginated.
/// The API identifies files by name, so when several directories contain the
/// same name only the first directory's file is listed (see [`find_media`]).
pub fn list_media(
    camera_dirs: &[PathBuf],
    skip: usize,
    limit: usize,
    filter_type: Option<&str>,
) -> MediaListing {
    let existing: Vec<&PathBuf> = camera_dirs.iter().filter(|dir| dir.is_dir()).collect();
    for dir in camera_dirs.iter().filter(|dir| !dir.is_dir()) {
        tracing::error!("Camera directory not found: {}", dir.display());
    }
    if existing.is_empty() {
        return MediaListing::error(skip, limit, "Camera directory not found");
    }

    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for dir in &existing {
        match scan(dir, filter_type) {
            Ok(found) => files.extend(found.into_iter().filter(|f| seen.insert(f.filename.clone()))),
            Err(err) => {
                tracing::error!("Error scanning directory {}: {err}", dir.display());
                return MediaListing::error(skip, limit, err.to_string());
            }
        }
    }

    files.sort_by(|a, b| b.mtime.total_cmp(&a.mtime));
    let total = files.len();
    tracing::info!(
        "Scanned {total} media files in {} folder(s). Returning skip={skip}, limit={limit}, filter={}",
        existing.len(),
        filter_type.unwrap_or("None"),
    );

    MediaListing {
        data: paginate(files, skip, limit),
        total,
        skip,
        limit,
        error: None,
    }
}

fn scan(camera_dir: &Path, filter_type: Option<&str>) -> std::io::Result<Vec<MediaFile>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(camera_dir)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        if !metadata.is_file() {
            continue;
        }
        let filename = entry.file_name().to_string_lossy().into_owned();
        let kind = media_type(&filename);
        if kind == MediaType::Unknown {
            continue;
        }
        // Unfiltered listings stay photos and videos only, as older app
        // versions show everything they get in the gallery grid.
        let wanted = match filter_type {
            Some(f) => f == kind.as_str(),
            None => kind != MediaType::Document,
        };
        if !wanted {
            continue;
        }
        let mtime = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        files.push(MediaFile {
            path: entry.path(),
            filename,
            media_type: kind,
            size: metadata.len(),
            mtime,
        });
    }
    Ok(files)
}

/// The file called `filename` in the first camera directory that has one.
pub fn find_media(camera_dirs: &[PathBuf], filename: &str) -> Option<PathBuf> {
    camera_dirs.iter().map(|dir| dir.join(filename)).find(|path| path.is_file())
}

fn paginate<T>(items: Vec<T>, skip: usize, limit: usize) -> Vec<T> {
    items.into_iter().skip(skip).take(limit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paginates_like_python_slicing() {
        let items: Vec<u32> = (0..10).collect();
        assert_eq!(paginate(items.clone(), 0, 3), vec![0, 1, 2]);
        assert_eq!(paginate(items.clone(), 8, 5), vec![8, 9]);
        assert!(paginate(items, 20, 5).is_empty());
    }

    #[test]
    fn lists_newest_first_with_filter() {
        let dir = std::env::temp_dir().join(format!("homelab-scan-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for (name, age_secs) in [
            ("old.jpg", 300),
            ("new.mp4", 0),
            ("mid.png", 100),
            ("notes.pdf", 50),
            ("skip.exe", 0),
        ] {
            let path = dir.join(name);
            fs::write(&path, b"x").unwrap();
            let mtime = std::time::SystemTime::now() - std::time::Duration::from_secs(age_secs);
            fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(mtime)
                .unwrap();
        }

        let dirs = [dir.clone()];
        let all = list_media(&dirs, 0, 50, None);
        let names: Vec<_> = all.data.iter().map(|f| f.filename.as_str()).collect();
        assert_eq!(names, ["new.mp4", "mid.png", "old.jpg"]);
        assert_eq!(all.total, 3);

        let images = list_media(&dirs, 0, 50, Some("image"));
        assert_eq!(images.total, 2);
        assert!(images.data.iter().all(|f| f.media_type == MediaType::Image));

        let docs = list_media(&dirs, 0, 50, Some("document"));
        let names: Vec<_> = docs.data.iter().map(|f| f.filename.as_str()).collect();
        assert_eq!(names, ["notes.pdf"]);

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn merges_folders_and_first_folder_wins() {
        let root = std::env::temp_dir().join(format!("homelab-multi-{}", std::process::id()));
        let (a, b) = (root.join("a"), root.join("b"));
        fs::create_dir_all(&a).unwrap();
        fs::create_dir_all(&b).unwrap();
        fs::write(a.join("same.jpg"), b"a").unwrap();
        fs::write(b.join("same.jpg"), b"bb").unwrap();
        fs::write(b.join("only-b.png"), b"b").unwrap();

        let dirs = [a.clone(), root.join("missing"), b.clone()];
        let listing = list_media(&dirs, 0, 50, None);
        assert!(listing.error.is_none());
        assert_eq!(listing.total, 2);
        let same = listing.data.iter().find(|f| f.filename == "same.jpg").unwrap();
        assert_eq!(same.size, 1);
        assert_eq!(find_media(&dirs, "same.jpg"), Some(a.join("same.jpg")));
        assert_eq!(find_media(&dirs, "only-b.png"), Some(b.join("only-b.png")));
        assert_eq!(find_media(&dirs, "nope.jpg"), None);

        fs::remove_dir_all(&root).unwrap();
    }
}
