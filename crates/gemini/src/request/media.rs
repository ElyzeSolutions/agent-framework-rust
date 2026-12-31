//! Images, sound, video and documents.

use agent_framework_core::types::{Content, MediaContent, detect_media_type};
use serde_json::{Value, json};

/// The media types by the end of an address.
const BY_ENDING: [(&str, &str); 32] = [
    ("aac", "audio/aac"),
    ("aif", "audio/x-aiff"),
    ("aiff", "audio/x-aiff"),
    ("avi", "video/x-msvideo"),
    ("bmp", "image/bmp"),
    ("css", "text/css"),
    ("csv", "text/csv"),
    ("flac", "audio/flac"),
    ("gif", "image/gif"),
    ("heic", "image/heic"),
    ("heif", "image/heif"),
    ("htm", "text/html"),
    ("html", "text/html"),
    ("jpeg", "image/jpeg"),
    ("jpg", "image/jpeg"),
    ("js", "text/javascript"),
    ("json", "application/json"),
    ("md", "text/markdown"),
    ("mov", "video/quicktime"),
    ("mp3", "audio/mpeg"),
    ("mp4", "video/mp4"),
    ("mpeg", "video/mpeg"),
    ("mpg", "video/mpeg"),
    ("ogg", "audio/ogg"),
    ("pdf", "application/pdf"),
    ("png", "image/png"),
    ("svg", "image/svg+xml"),
    ("txt", "text/plain"),
    ("wav", "audio/x-wav"),
    ("webm", "video/webm"),
    ("webp", "image/webp"),
    ("xml", "text/xml"),
];

/// Writes a file as a part. `None` when there is nothing that Gemini can read.
pub(crate) fn write(content: &Content, file: &MediaContent) -> Option<Value> {
    let media_type = file.media_type.as_deref().filter(|name| !name.is_empty());
    if file.uri.starts_with("data:") {
        return inline(content, media_type);
    }
    if file.uri.is_empty() {
        tracing::warn!("Skipping uri content for Gemini: missing uri");
        return None;
    }
    let Some(media_type) = media_type.or_else(|| by_ending(&file.uri)) else {
        // The address can hold a signature, so the log does not show it.
        tracing::warn!(
            "Could not determine media_type for URI content; sending to Gemini without one"
        );
        return Some(json!({"fileData": {"fileUri": file.uri}}));
    };
    Some(json!({"fileData": {"fileUri": file.uri, "mimeType": media_type}}))
}

fn inline(content: &Content, media_type: Option<&str>) -> Option<Value> {
    let (Ok(Some(bytes)), Ok(Some(text))) = (content.bytes(), content.base64_data()) else {
        tracing::warn!("Skipping data content for Gemini: data URI is not valid base64");
        return None;
    };
    if bytes.is_empty() {
        tracing::warn!("Skipping data content for Gemini: no data found in URI");
        return None;
    }
    let Some(media_type) = media_type.or_else(|| detect_media_type(&bytes)) else {
        tracing::warn!("Skipping data content for Gemini: missing media_type");
        return None;
    };
    let text: String = text.split_ascii_whitespace().collect();
    Some(json!({"inlineData": {"data": text, "mimeType": media_type}}))
}

fn by_ending(uri: &str) -> Option<&'static str> {
    let path = uri.split(['?', '#']).next()?;
    let name = path.rsplit('/').next()?;
    let (_, ending) = name.rsplit_once('.')?;
    let known = BY_ENDING
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(ending));
    known.map(|(_, media_type)| *media_type)
}
