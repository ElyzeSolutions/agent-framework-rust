//! Results of tools that the service ran for a function call.

use std::sync::Arc;

use agent_framework_core::types::{Content, FunctionResult, HostedFile, Letters, spaced_json};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::Value;

use super::json::{Fields, Props, raw};

/// The result in a `function_call_output`. There is none while the tool works, and none for a result without a call.
pub(super) fn function_result(item: &Arc<Value>) -> Option<Content> {
    let output = item
        .field("output")
        .filter(|_| item.text("status") != Some("in_progress"))?;
    let Some(call_id) = item.filled("call_id") else {
        tracing::debug!("a result without a call id is left out");
        return None;
    };
    let mut content = match output {
        Value::String(text) => Content::function_result(call_id, text.as_str()),
        Value::Array(parts) => {
            let parts = parts.iter().map(|part| {
                // A part of an unknown form stays as text. A result must not fail an answer.
                output_part(part).unwrap_or_else(|| json_text(part))
            });
            FunctionResult::new(call_id, parts.collect()).into()
        }
        other => FunctionResult::new(call_id, vec![json_text(other)]).into(),
    };
    if let Some(result) = content.as_function_result_mut() {
        result.status = item.status();
    }
    content.additional_properties = Props::default()
        .both("item_type", item.kind())
        .both("item_id", item.filled("id"))
        .both("name", item.filled("name"))
        .flat("status", item.text("status"))
        .build();
    content.raw = raw(item);
    Some(content)
}

fn json_text(part: &Value) -> Content {
    Content::text(spaced_json(part, Letters::Ascii, false))
}

/// Reads one part by its fields and not by its type. So a new type with a known field still works.
fn output_part(part: &Value) -> Option<Content> {
    let kind = part.kind();
    if kind == "input_text"
        && let Some(text) = part.text("text")
    {
        return Some(Content::text(text));
    }
    let name = part.filled("filename");
    let mut content =
        if let Some(address) = part.filled("image_url").or_else(|| part.filled("file_url")) {
            let path = address.split_once('?').map_or(address, |(path, _)| path);
            // A `data:` address names its type itself.
            let path = (!address.starts_with("data:")).then_some(path);
            let media_type = path.and_then(media_type_of_name);
            let mut content = Content::uri(address, media_type).ok()?;
            if let Some(media) = content.as_media_mut() {
                media.name = name.map(str::to_owned);
            }
            content
        } else if let Some(file_id) = part.filled("file_id") {
            HostedFile {
                file_id: file_id.to_owned(),
                media_type: name.and_then(media_type_of_name).map(str::to_owned),
                name: name.map(str::to_owned),
            }
            .into()
        } else {
            let data = part.text("file_data")?;
            let data = match data.strip_prefix("data:") {
                Some(address) => address.split_once(',')?.1,
                None => data,
            };
            let bytes = BASE64.decode(data).ok()?;
            let media_type = name.and_then(media_type_of_name);
            Content::data(bytes, media_type.unwrap_or("application/octet-stream"))
        };
    let kind = Some(kind).filter(|kind| matches!(*kind, "input_image" | "input_file"));
    let detail = part.field("detail");
    content.additional_properties = Props::default()
        .ours("image_detail", detail.cloned())
        .flat("detail", detail.cloned())
        .ours("content_type", kind)
        .flat("openai_content_type", kind)
        .flat("filename", name)
        .build();
    Some(content)
}

/// The media type that the ending of a file name stands for.
fn media_type_of_name(name: &str) -> Option<&'static str> {
    let (_, ending) = name.rsplit_once('.')?;
    let ending = ending.to_ascii_lowercase();
    let known = TYPES
        .iter()
        .find(|(endings, _)| endings.split(' ').any(|known| known == ending));
    known.map(|(_, media_type)| *media_type)
}

/// The endings of files that a tool or a model works with.
const TYPES: [(&str, &str); 38] = [
    ("pdf", "application/pdf"),
    ("txt text log c h py", "text/plain"),
    ("csv", "text/csv"),
    ("tsv", "text/tab-separated-values"),
    ("md markdown", "text/markdown"),
    ("htm html", "text/html"),
    ("css", "text/css"),
    ("js mjs", "text/javascript"),
    ("xml xsl", "text/xml"),
    ("rtf", "application/rtf"),
    ("json", "application/json"),
    ("yaml yml", "application/yaml"),
    ("zip", "application/zip"),
    ("tar", "application/x-tar"),
    ("gz", "application/gzip"),
    ("doc dot", "application/msword"),
    ("xls xlb", "application/vnd.ms-excel"),
    ("ppt pps pot", "application/vnd.ms-powerpoint"),
    (
        "docx",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
    ),
    (
        "xlsx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    ),
    (
        "pptx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    ),
    ("odt", "application/vnd.oasis.opendocument.text"),
    ("epub", "application/epub+zip"),
    ("png", "image/png"),
    ("jpg jpeg jpe", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("bmp", "image/bmp"),
    ("svg", "image/svg+xml"),
    ("tif tiff", "image/tiff"),
    ("ico", "image/vnd.microsoft.icon"),
    ("heic", "image/heic"),
    ("mp3", "audio/mpeg"),
    ("wav", "audio/x-wav"),
    ("mp4 m4v", "video/mp4"),
    ("mov", "video/quicktime"),
    ("webm", "video/webm"),
    ("bin exe", "application/octet-stream"),
];
