//! The text of a filled prompt.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

/// The text of a prompt. Several messages give a JSON list of texts, and a file gives its JSON.
#[must_use]
pub fn prompt_text(result: &JsonMap) -> String {
    let messages = result.get("messages").and_then(Value::as_array);
    let contents = messages
        .into_iter()
        .flatten()
        .filter_map(|message| message.get("content"));
    let mut texts: Vec<String> = contents.map(text).collect();
    if texts.len() <= 1 {
        return texts.pop().unwrap_or_default();
    }
    Value::from(texts).to_string()
}

fn text(block: &Value) -> String {
    let field = |value: &Value, key: &str| value.get(key).cloned().unwrap_or_default();
    match block.get("type").and_then(Value::as_str) {
        Some("text") => return field(block, "text").as_str().unwrap_or_default().to_owned(),
        Some(kind @ ("image" | "audio")) => json!({
            "type": kind,
            "data": field(block, "data"),
            "mimeType": field(block, "mimeType"),
        }),
        Some("resource") => {
            let resource = field(block, "resource");
            if let Some(text) = resource.get("text").and_then(Value::as_str) {
                return text.to_owned();
            }
            json!({
                "type": "blob",
                "data": field(&resource, "blob"),
                "mimeType": field(&resource, "mimeType"),
            })
        }
        _ => block.clone(),
    }
    .to_string()
}
