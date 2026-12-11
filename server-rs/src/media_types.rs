use serde::Serialize;

pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tiff"];
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "avi", "mkv", "webm", "m4v"];
pub const DOCUMENT_EXTENSIONS: &[&str] = &[
    "pdf", "doc", "docx", "odt", "rtf", "txt", "md", "ppt", "pptx", "pps", "ppsx", "odp", "xls",
    "xlsx", "ods", "csv", "epub",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaType {
    Image,
    Video,
    Document,
    Unknown,
}

impl MediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Video => "video",
            Self::Document => "document",
            Self::Unknown => "unknown",
        }
    }
}

/// Lowercased text after the last `.`, or `None` if the name has no dot.
pub fn extension(filename: &str) -> Option<String> {
    filename
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
}

pub fn media_type(filename: &str) -> MediaType {
    match extension(filename) {
        Some(ext) if IMAGE_EXTENSIONS.contains(&ext.as_str()) => MediaType::Image,
        Some(ext) if VIDEO_EXTENSIONS.contains(&ext.as_str()) => MediaType::Video,
        Some(ext) if DOCUMENT_EXTENSIONS.contains(&ext.as_str()) => MediaType::Document,
        _ => MediaType::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_by_extension_case_insensitively() {
        assert_eq!(media_type("IMG_001.JPG"), MediaType::Image);
        assert_eq!(media_type("clip.final.MoV"), MediaType::Video);
        assert_eq!(media_type("Report.PDF"), MediaType::Document);
        assert_eq!(media_type("slides.pptx"), MediaType::Document);
        assert_eq!(media_type("setup.exe"), MediaType::Unknown);
        assert_eq!(media_type("README"), MediaType::Unknown);
        assert_eq!(media_type("trailing."), MediaType::Unknown);
    }

    #[test]
    fn serializes_lowercase() {
        assert_eq!(serde_json::to_string(&MediaType::Video).unwrap(), "\"video\"");
        assert_eq!(serde_json::to_string(&MediaType::Document).unwrap(), "\"document\"");
    }
}
