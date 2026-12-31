//! The result of a tool as text for a model.

use agent_framework_core::types::{Content, ContentKind, Letters, ToolOutput, spaced_json};
use serde_json::Value;

/// What stands in the place of a result that is not there.
pub(crate) const NO_RESULT: &str = "no result";

/// A text as it is, the texts of a list with a line break between them, and all other values as JSON.
pub(crate) fn value_text(value: &Value) -> String {
    match value {
        Value::Null => NO_RESULT.to_owned(),
        Value::String(text) => text.clone(),
        Value::Array(items) => {
            let texts: Vec<_> = items.iter().filter_map(text_item).collect();
            if texts.is_empty() {
                json(value)
            } else {
                texts.join("\n")
            }
        }
        _ => json(value),
    }
}

/// The text of a part in the form `{"type": "text", "text": "..."}`.
fn text_item(item: &Value) -> Option<&str> {
    let text = item.get("text")?.as_str()?;
    (item.get("type")?.as_str()? == "text").then_some(text)
}

fn json(value: &Value) -> String {
    spaced_json(value, Letters::Unicode, false)
}

pub(crate) fn output_text(output: &ToolOutput) -> String {
    match output {
        ToolOutput::Json(value) => value_text(value),
        ToolOutput::Content(content) => contents_text(std::slice::from_ref(&**content)),
        ToolOutput::List(items) => {
            let contents: Vec<_> = items.iter().filter_map(content).cloned().collect();
            if contents.is_empty() {
                value_text(&serde_json::to_value(output).unwrap_or_default())
            } else {
                contents_text(&contents)
            }
        }
    }
}

fn content(output: &ToolOutput) -> Option<&Content> {
    match output {
        ToolOutput::Content(content) => Some(content),
        _ => None,
    }
}

/// The texts of contents. Without any text, a short note about each content.
pub(crate) fn contents_text(contents: &[Content]) -> String {
    let texts: Vec<_> = contents.iter().filter_map(Content::as_text).collect();
    if texts.is_empty() {
        items_text(contents)
    } else {
        texts.join("\n")
    }
}

/// All parts of a result: texts, errors and notes about files. It never has the bytes of a file.
pub(crate) fn items_text(items: &[Content]) -> String {
    let texts = items.iter().map(|item| match &item.kind {
        ContentKind::Text(text) if !text.text.is_empty() => text.text.clone(),
        ContentKind::Error(error) => {
            let parts = [error.message.as_deref(), error.error_details.as_deref()];
            let parts: Vec<_> = parts
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect();
            let label = parts.join(": ");
            match error.error_code.as_deref().unwrap_or_default() {
                "" => label,
                code => format!("error({code}): {label}"),
            }
        }
        _ => note(item),
    });
    let texts: Vec<_> = texts.filter(|text| !text.is_empty()).collect();
    texts.join("\n")
}

/// What a file is. A file inside of the message has its bytes in its address, so the address is not here.
fn note(item: &Content) -> String {
    let mut details = Vec::new();
    let mut add = |name: &str, value: Option<&str>| {
        if let Some(value) = value.filter(|value| !value.is_empty()) {
            details.push(format!("{name}={value}"));
        }
    };
    add("media_type", item.media_type());
    match &item.kind {
        ContentKind::Uri(media) => {
            add(
                "uri",
                Some(&media.uri)
                    .filter(|uri| !uri.starts_with("data:"))
                    .map(String::as_str),
            );
            add("file_id", media.file_id.as_deref());
            add("name", media.name.as_deref());
        }
        ContentKind::Data(media) => {
            add(
                "path",
                item.additional_properties
                    .get("path")
                    .and_then(Value::as_str),
            );
            add("file_id", media.file_id.as_deref());
            add("name", media.name.as_deref());
        }
        ContentKind::HostedFile(file) => {
            add("file_id", Some(&file.file_id));
            add("name", file.name.as_deref());
        }
        _ => {}
    }
    let kind = item.type_name();
    if details.is_empty() {
        format!("{kind} content")
    } else {
        format!("{kind} content ({})", details.join(", "))
    }
}
