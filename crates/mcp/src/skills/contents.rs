//! The text and the bytes in the answer to `resources/read`.

use agent_framework_core::types::JsonMap;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

/// Bytes and their media type.
pub(super) struct Blob {
    pub(super) bytes: Vec<u8>,
    pub(super) media_type: Option<String>,
}

fn parts(result: &JsonMap) -> impl Iterator<Item = &Value> {
    result
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// All texts, one line each.
pub(super) fn text(result: &JsonMap) -> String {
    let texts = parts(result).filter_map(|part| part.get("text").and_then(Value::as_str));
    texts.collect::<Vec<_>>().join("\n")
}

/// The first part with bytes. An error means that the bytes are no Base64.
pub(super) fn blob(result: &JsonMap) -> Option<Result<Blob, base64::DecodeError>> {
    let mut blobs = parts(result).filter_map(|part| {
        let blob = part.get("blob").and_then(Value::as_str)?;
        Some((part, blob))
    });
    let (part, blob) = blobs.next()?;
    // Some servers send a whole data URI.
    let blob = blob.strip_prefix("data:").map_or(blob, |uri| {
        uri.split_once(',').map_or(uri, |(_, data)| data)
    });
    let media_type = part.get("mimeType").and_then(Value::as_str);
    Some(STANDARD.decode(blob).map(|bytes| Blob {
        bytes,
        media_type: media_type.map(str::to_owned),
    }))
}
