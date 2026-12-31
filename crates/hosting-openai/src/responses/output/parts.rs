//! Contents as parts of an item: the output of a tool, files, code and pictures.

use agent_framework_core::types::{
    Arguments, Content, ContentKind, FunctionResult, Letters, ToolOutput, get_property, spaced_json,
};
use serde_json::{Value, json};

use crate::media::sound_format;

/// A property of the OpenAI client: `openai.<key>`, or the older name at the top.
pub(super) fn own<'a>(content: &'a Content, key: &str, older: &str) -> Option<&'a str> {
    let properties = &content.additional_properties;
    let value = get_property(properties, "openai", key).filter(|value| !value.is_null());
    let value = value.or_else(|| properties.get(older));
    value?.as_str().filter(|text| !text.is_empty())
}

pub(super) fn arguments_text(arguments: Option<&Arguments>) -> String {
    match arguments {
        None => String::new(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => json_text(&Value::Object(map.clone())),
    }
}

fn json_text(value: &Value) -> String {
    spaced_json(value, Letters::Ascii, false)
}

/// The JSON of a content that the API has no form for.
pub(super) fn content_text(content: &Content) -> String {
    json_text(&Value::Object(content.to_json()))
}

/// The text of a failure in the answer.
pub(super) fn error_text(content: &Content) -> Option<String> {
    let ContentKind::Error(error) = &content.kind else {
        return None;
    };
    let message = error.message.as_deref().filter(|text| !text.is_empty());
    let message = message.unwrap_or("Unknown error");
    let code = error.error_code.as_deref().filter(|code| !code.is_empty());
    Some(match code {
        Some(code) => format!("Error {code}: {message}"),
        None => message.to_owned(),
    })
}

/// What a tool gave. The reason of a failure is not for the caller: only a fixed text tells about it, when the tool wrote nothing.
pub(super) fn result_output(result: &FunctionResult) -> Value {
    let parts = result.items.as_deref().unwrap_or_default();
    let parts: Vec<_> = parts.iter().filter_map(input_part).collect();
    let is_visible = |part: &Value| {
        part.get("type").and_then(Value::as_str) != Some("input_text")
            || part.get("text").and_then(Value::as_str) != Some("")
    };
    let text = match &result.result {
        None => Some(""),
        Some(Value::String(text)) => Some(text.as_str()),
        Some(_) => None,
    };
    if result.exception.is_some() && text == Some("") && !parts.iter().any(is_visible) {
        return Value::from("Error: Function failed.");
    }
    if !parts.is_empty() {
        return Value::Array(parts);
    }
    match (text, &result.result) {
        (None, Some(value)) => Value::from(json_text(value)),
        (text, _) => Value::from(text.unwrap_or_default()),
    }
}

fn is_picture(content: &Content, uri: &str) -> bool {
    let kind = content.media_type().unwrap_or_default();
    kind.starts_with("image/") || uri.starts_with("data:image/")
}

/// A part of the output of a tool.
fn input_part(content: &Content) -> Option<Value> {
    let part = match &content.kind {
        ContentKind::Text(text) => json!({"type": "input_text", "text": text.text}),
        ContentKind::Data(media) | ContentKind::Uri(media) if media.uri.is_empty() => return None,
        ContentKind::Data(media) | ContentKind::Uri(media) if is_picture(content, &media.uri) => {
            json!({"type": "input_image", "image_url": media.uri, "detail": "auto"})
        }
        ContentKind::Data(media) | ContentKind::Uri(media) => {
            json!({"type": "input_file", "file_url": media.uri})
        }
        ContentKind::HostedFile(file) if file.file_id.is_empty() => return None,
        ContentKind::HostedFile(file) => json!({"type": "input_file", "file_id": file.file_id}),
        _ => json!({"type": "input_text", "text": content_text(content)}),
    };
    Some(part)
}

/// A picture, a sound or a file as a part of a message.
pub(super) fn media_part(content: &Content) -> Option<Value> {
    let detail = || {
        let detail = own(content, "image_detail", "detail");
        detail.unwrap_or("auto").to_owned()
    };
    if let ContentKind::HostedFile(file) = &content.kind {
        let is_image = file
            .media_type
            .as_deref()
            .is_some_and(|kind| kind.starts_with("image/"));
        return Some(if is_image {
            json!({"type": "input_image", "file_id": file.file_id, "detail": detail()})
        } else {
            json!({"type": "input_file", "file_id": file.file_id})
        });
    }
    let media = content.as_media()?;
    if is_picture(content, &media.uri) {
        return Some(json!({"type": "input_image", "image_url": media.uri, "detail": detail()}));
    }
    let data = content.base64_data().ok().flatten();
    let kind = content.media_type().unwrap_or_default();
    Some(match data {
        Some(data) if kind.starts_with("audio/") => {
            json!({"type": "input_audio", "input_audio": {"data": data, "format": sound_format(kind)}})
        }
        Some(_) => {
            let name = media.name.as_deref().unwrap_or("file");
            json!({"type": "input_file", "file_data": media.uri, "filename": name})
        }
        None => json!({"type": "input_file", "file_url": media.uri}),
    })
}

/// The code of a call.
pub(super) fn code_text(inputs: Option<&[Content]>) -> Value {
    let texts = inputs.unwrap_or_default().iter();
    let text: String = texts.filter_map(Content::as_text).collect();
    if text.is_empty() {
        Value::Null
    } else {
        Value::from(text)
    }
}

/// What the code wrote and drew.
pub(super) fn code_outputs(outputs: Option<&[Content]>) -> Value {
    let outputs = outputs.unwrap_or_default().iter();
    let outputs = outputs.filter_map(|output| match &output.kind {
        ContentKind::Text(text) => Some(json!({"type": "logs", "logs": text.text})),
        ContentKind::Data(media) | ContentKind::Uri(media) if !media.uri.is_empty() => {
            Some(json!({"type": "image", "url": media.uri}))
        }
        _ => None,
    });
    let outputs: Vec<_> = outputs.collect();
    if outputs.is_empty() {
        Value::Null
    } else {
        Value::Array(outputs)
    }
}

/// The picture that a tool made: its bytes in base64, or its address.
pub(super) fn picture(output: &ToolOutput) -> Option<String> {
    let of_uri = |uri: &str| {
        let data = uri.split_once(";base64,").map(|(_, data)| data);
        (!uri.is_empty()).then(|| data.unwrap_or(uri).to_owned())
    };
    match output {
        ToolOutput::Content(content) => of_uri(&content.as_media()?.uri),
        ToolOutput::List(outputs) => outputs.iter().find_map(|output| match output {
            ToolOutput::Content(_) => picture(output),
            _ => None,
        }),
        ToolOutput::Json(Value::String(text)) => Some(text.clone()),
        ToolOutput::Json(_) => None,
    }
}

/// The output of a tool of an MCP server as one text.
pub(super) fn output_text(output: Option<&ToolOutput>) -> String {
    match output {
        None | Some(ToolOutput::Json(Value::Null)) => String::new(),
        Some(ToolOutput::Json(value)) => plain_text(value),
        Some(ToolOutput::Content(content)) => match content.as_text() {
            Some(text) => text.to_owned(),
            None => content_text(content),
        },
        Some(ToolOutput::List(outputs)) => outputs
            .iter()
            .map(|output| output_text(Some(output)))
            .collect(),
    }
}

fn plain_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) => items.iter().map(plain_text).collect(),
        other => json_text(other),
    }
}
