//! The content of a message of the client.

use agent_framework_core::types::{Content, JsonMap, Result};
use serde_json::Value;

use super::media::{is_medium, part_type, read_medium};
use crate::json::text_of;

/// Reads the content of a message: a text, or a list of texts and media.
///
/// A part that nobody knows becomes text, so nothing that a person wrote gets lost.
///
/// # Errors
///
/// A medium has an address that is not allowed. See [`read_medium`].
pub fn read_content(content: &Value) -> Result<Vec<Content>> {
    match content {
        Value::Null => Ok(Vec::new()),
        Value::Array(items) => {
            let mut contents = Vec::with_capacity(items.len());
            for item in items {
                contents.extend(read_part(item)?);
            }
            Ok(contents)
        }
        other => Ok(vec![Content::text(text_of(other))]),
    }
}

fn read_part(item: &Value) -> Result<Option<Content>> {
    let Value::Object(part) = item else {
        return Ok(Some(Content::text(text_of(item))));
    };
    let kind = part_type(part);
    if kind == "text" || kind == "input_text" {
        let text = part.get("text").map_or_else(String::new, text_of);
        return Ok(Some(Content::text(text)));
    }
    if kind == "input_image" {
        let mut part: JsonMap = part.clone();
        part.insert("type".to_owned(), "image".into());
        return read_medium(&part);
    }
    if is_medium(&kind) {
        return read_medium(part);
    }
    let text = match part.get("text") {
        Some(Value::String(text)) => text.clone(),
        _ => text_of(item),
    };
    Ok(Some(Content::text(text)))
}
