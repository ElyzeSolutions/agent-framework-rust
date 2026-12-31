//! Pictures, sounds, films and documents in a message.

use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, JsonMap, MediaContent, Result,
};
use base64::Engine;
use base64::prelude::BASE64_STANDARD as BASE64;
use serde_json::{Value, json};

use crate::json::{first, text_of};

/// The key in a stored message for the kind of a medium, when its media type does not say it.
pub(super) const MEDIA_KIND: &str = "_agentFrameworkMediaType";

const KINDS: [&str; 4] = ["image", "audio", "video", "document"];

/// Where the data of a medium is.
#[derive(Debug, Default)]
pub(super) struct Source {
    pub url: Option<Value>,
    pub data: Option<Value>,
    pub id: Option<Value>,
    pub media_type: Option<Value>,
}

impl Source {
    /// Reads the form of the protocol (`source.value`) and older forms (`source.url`, `source.data`, `url`, `data`).
    pub fn read(part: &JsonMap) -> Self {
        let get = |fields: &JsonMap, names: &[&str]| first(fields, names).cloned();
        let mut found = Self {
            url: get(part, &["url", "uri"]),
            data: get(part, &["data"]),
            id: get(part, &["id"]),
            media_type: get(part, &["mimeType", "mime_type"]),
        };
        let Some(Value::Object(source)) = part.get("source") else {
            return found;
        };
        if let Some(Value::String(name)) = get(source, &["mimeType", "mime_type"]) {
            found.media_type = Some(name.into());
        }
        let kind = source.get("type").map_or_else(String::new, text_of);
        match kind.to_lowercase().as_str() {
            "url" | "uri" => found.url = get(source, &["value", "url", "uri"]),
            "base64" | "data" | "binary" => found.data = get(source, &["value", "data"]),
            "id" | "file" => found.id = get(source, &["value", "id"]),
            _ => {
                found.url = get(source, &["url", "uri"]).or(found.url);
                found.data = get(source, &["value", "data"]).or(found.data);
                found.id = get(source, &["id"]).or(found.id);
            }
        }
        found
    }

    fn text(value: Option<&Value>) -> Option<&str> {
        value
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
    }
}

/// The type of a part in small letters.
pub(super) fn part_type(part: &JsonMap) -> String {
    part.get("type")
        .map_or_else(String::new, |name| text_of(name).to_lowercase())
}

/// Is this the type of a medium?
pub(super) fn is_medium(part_type: &str) -> bool {
    part_type == "binary" || KINDS.contains(&part_type)
}

/// The kind of a medium with this media type.
fn kind_of(media_type: &str) -> &'static str {
    let top = media_type.split('/').next().unwrap_or_default();
    KINDS
        .into_iter()
        .take(3)
        .find(|kind| kind.eq_ignore_ascii_case(top))
        .unwrap_or("document")
}

/// The media type for a part that does not say it.
fn usual_media_type(part_type: &str) -> &'static str {
    match part_type {
        "image" => "image/*",
        "audio" => "audio/*",
        "video" => "video/*",
        _ => "application/octet-stream",
    }
}

fn refused(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, message)
}

/// The scheme of an address in small letters; empty when it has none.
fn scheme(uri: &str) -> Result<String> {
    let after = uri.split_once("//").map_or("", |(_, after)| after);
    let host = after.split(['/', '?', '#']).next().unwrap_or_default();
    if host.contains('[') != host.contains(']') {
        return Err(refused("Invalid AG-UI multimodal URI."));
    }
    let name = uri.split_once(':').map_or("", |(name, _)| name);
    let is_scheme = name.starts_with(|first: char| first.is_ascii_alphabetic())
        && name
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || "+-.".contains(letter));
    Ok(if is_scheme {
        name.to_ascii_lowercase()
    } else {
        String::new()
    })
}

fn is_allowed(scheme: &str) -> bool {
    matches!(scheme, "data" | "http" | "https")
}

/// Reads a medium of the client. Without any data there is nothing.
///
/// # Errors
///
/// The address has a scheme other than `http`, `https` and `data`, or the part names a file by its id. The server does
/// not know who may read that file, so the application must put the data in its place before.
pub fn read_medium(part: &JsonMap) -> Result<Option<Content>> {
    let source = Source::read(part);
    let media_type = Source::text(source.media_type.as_ref())
        .unwrap_or_else(|| usual_media_type(&part_type(part)));
    if let Some(uri) = Source::text(source.url.as_ref()) {
        let scheme = scheme(uri)?;
        if !is_allowed(&scheme) {
            let shown = if scheme.is_empty() {
                "<missing>"
            } else {
                &scheme
            };
            return Err(refused(format!(
                "Unsupported AG-UI multimodal URI scheme: {shown}."
            )));
        }
        return Content::uri(uri, Some(media_type)).map(Some);
    }
    if let Some(data) = Source::text(source.data.as_ref()) {
        return read_data(data, media_type).map(Some);
    }
    if Source::text(source.id.as_ref()).is_some() {
        return Err(refused(
            "Unresolved AG-UI multimodal binary references are unsupported; resolve them through application-owned \
             policy before submitting content.",
        ));
    }
    Ok(None)
}

/// A medium of the framework that a client sent, with only its address and its media type. Nothing when the address is not allowed.
///
/// It can also name a file of the model service by an id. The server does not know who may read that file.
pub(super) fn sent_medium(content: &Content) -> Option<Content> {
    let MediaContent {
        uri, media_type, ..
    } = content.as_media()?;
    let is_fine = scheme(uri).is_ok_and(|scheme| is_allowed(&scheme));
    is_fine
        .then(|| Content::uri(uri, media_type.as_deref()).ok())
        .flatten()
}

fn read_data(data: &str, media_type: &str) -> Result<Content> {
    if data.starts_with("data:") {
        return Content::uri(data, Some(media_type));
    }
    if let Ok(bytes) = BASE64.decode(data) {
        return Ok(Content::data(bytes, media_type));
    }
    // Some clients break the text into lines.
    let letters: String = data
        .chars()
        .filter(|letter| letter.is_ascii_alphanumeric() || "+/=".contains(*letter))
        .collect();
    if let Ok(bytes) = BASE64.decode(letters) {
        return Ok(Content::data(bytes, media_type));
    }
    tracing::warn!("Failed to decode AG-UI media payload as base64; falling back to data URI");
    Content::uri(format!("data:{media_type};base64,{data}"), Some(media_type))
}

/// A medium of the framework as a part of a message of the protocol.
pub(super) fn write_medium(content: &Content) -> Option<Value> {
    let is_data = matches!(content.kind, ContentKind::Data(_));
    let MediaContent {
        uri, media_type, ..
    } = content.as_media()?;
    if uri.is_empty() {
        return None;
    }
    let mut source = match base64_of(uri).filter(|_| is_data) {
        Some((_, data)) => json!({"type": "data", "value": data}),
        None => json!({"type": "url", "value": uri}),
    };
    if let (Some(name), Some(fields)) = (media_type, source.as_object_mut()) {
        fields.insert("mimeType".to_owned(), name.as_str().into());
    }
    let kind = kind_of(media_type.as_deref().unwrap_or_default());
    Some(json!({"type": kind, "source": source}))
}

/// The media type and the data of a `data:` address in base64.
fn base64_of(uri: &str) -> Option<(&str, &str)> {
    let (head, data) = uri.split_once(',')?;
    let mut parameters = head.strip_prefix("data:")?.split(';');
    let media_type = parameters.next().unwrap_or_default();
    parameters
        .any(|parameter| parameter.eq_ignore_ascii_case("base64"))
        .then_some((media_type, data))
}

/// The form in which a medium is stored: `binary` with `url`, `data` or `id`.
pub(super) fn stored_medium(part: &JsonMap) -> Result<Value> {
    let source = Source::read(part);
    let kind = part_type(part);
    let media_type = match &source.media_type {
        None => usual_media_type(&kind),
        Some(Value::String(name)) => name,
        Some(_) => {
            return Err(refused(
                "AG-UI multimodal content requires a string MIME type.",
            ));
        }
    };
    let mut stored = JsonMap::from_iter([
        ("type".to_owned(), Value::from("binary")),
        ("mimeType".to_owned(), Value::from(media_type)),
    ]);
    let named = known_kind(part).unwrap_or(&kind);
    if KINDS.contains(&named) && named != kind_of(media_type) {
        stored.insert(MEDIA_KIND.to_owned(), named.into());
    }
    for (name, value) in [
        ("url", source.url),
        ("data", source.data),
        ("id", source.id),
    ] {
        if let Some(Value::String(text)) = value {
            stored.insert(name.to_owned(), text.into());
        }
    }
    Ok(Value::Object(stored))
}

fn known_kind(part: &JsonMap) -> Option<&str> {
    let kind = part.get(MEDIA_KIND)?.as_str()?;
    KINDS.contains(&kind).then_some(kind)
}

/// A stored medium in the form of the protocol. A part that is no stored medium stays as it is.
pub(super) fn shown_medium(part: &Value) -> Result<Value> {
    let Some(fields) = part
        .as_object()
        .filter(|fields| fields.get("type") == Some(&Value::from("binary")))
    else {
        return Ok(part.clone());
    };
    let mut media_type = match fields.get("mimeType") {
        None | Some(Value::Null) => "",
        Some(Value::String(name)) => name,
        Some(_) => {
            return Err(refused(
                "AG-UI binary snapshot content requires a string MIME type.",
            ));
        }
    };
    let data = first(fields, &["data"]);
    let mut source = if let Some(url) = first(fields, &["url"]) {
        json!({"type": "url", "value": url})
    } else if let Some(text) = data
        .and_then(Value::as_str)
        .filter(|text| text.starts_with("data:"))
    {
        match base64_of(text) {
            Some((named, data)) => {
                if media_type.is_empty() {
                    media_type = named;
                }
                json!({"type": "data", "value": data})
            }
            None => json!({"type": "url", "value": text}),
        }
    } else if let Some(data) = data {
        json!({"type": "data", "value": data})
    } else if let Some(id) = first(fields, &["id"]) {
        json!({"type": "file", "value": id})
    } else {
        return Err(refused(
            "AG-UI binary snapshot content requires a URL, data, or file ID.",
        ));
    };
    if let Some(source) = source.as_object_mut()
        && !media_type.is_empty()
    {
        source.insert("mimeType".to_owned(), media_type.into());
    }
    let kind = known_kind(fields).unwrap_or_else(|| kind_of(media_type));
    let mut shown = json!({"type": kind, "source": source});
    if let (Some(id), Some(shown)) = (first(fields, &["id"]), shown.as_object_mut()) {
        shown.insert("id".to_owned(), id.clone());
    }
    Ok(shown)
}

/// The text in the place of a medium that this version does not accept any more.
const OLD_MEDIUM: &str = "[Unsupported legacy media omitted by AG-UI URI policy.]";

/// Replaces media with an address that is not allowed. Old conversations of the server can have them, and they must
/// still open. Gives the number of replaced parts.
pub(crate) fn replace_old_media(messages: &mut [JsonMap]) -> usize {
    let mut replaced = 0;
    for message in messages {
        let Some(Value::Array(parts)) = message.get_mut("content") else {
            continue;
        };
        for part in parts {
            if part.as_object().is_some_and(is_old_medium) {
                *part = json!({"type": "text", "text": OLD_MEDIUM});
                replaced += 1;
            }
        }
    }
    replaced
}

fn is_old_medium(part: &JsonMap) -> bool {
    let kind = part_type(part);
    if !is_medium(kind.strip_prefix("input_").unwrap_or(&kind)) {
        return false;
    }
    let source = Source::read(part);
    if let Some(uri) = Source::text(source.url.as_ref()) {
        !scheme(uri).is_ok_and(|scheme| is_allowed(&scheme))
    } else {
        Source::text(source.data.as_ref()).is_none() && Source::text(source.id.as_ref()).is_some()
    }
}
