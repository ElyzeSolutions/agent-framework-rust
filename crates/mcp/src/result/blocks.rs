//! Contents of the framework from the blocks of the protocol.

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Raw, Result, ToolOutput};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

const UNKNOWN_FILE: &str = "application/octet-stream";

fn text_of<'a>(block: &'a Value, key: &str) -> Option<&'a str> {
    block.get(key)?.as_str()
}

/// The JSON of a block as text. The model can still read a block that we cannot convert.
fn as_json(block: &Value) -> Content {
    Content::text(block.to_string())
}

/// One block of the result of a tool. Each block gives exactly one content.
pub(super) fn result_content(block: &Value) -> Content {
    let content = match text_of(block, "type") {
        Some("text") => text_of(block, "text").map(Content::text),
        Some("image" | "audio") => file(block, "data"),
        Some("resource_link") => {
            let uri = text_of(block, "uri").unwrap_or_default();
            Content::uri(uri, text_of(block, "mimeType")).ok()
        }
        Some("resource") => block.get("resource").and_then(resource),
        _ => None,
    };
    content.unwrap_or_else(|| as_json(block))
}

/// The content of an embedded resource.
fn resource(resource: &Value) -> Option<Content> {
    if let Some(text) = text_of(resource, "text") {
        return Some(Content::text(text));
    }
    file(resource, "blob")
}

/// A file as a `data:` address. The bytes are not decoded: the text is the same in the address.
fn file(block: &Value, key: &str) -> Option<Content> {
    let data = text_of(block, key)?;
    let media_type = text_of(block, "mimeType").unwrap_or(UNKNOWN_FILE);
    let uri = if data.starts_with("data:") {
        data.to_owned()
    } else {
        // A wrong text would break the request to the model later.
        STANDARD.decode(data).ok()?;
        format!("data:{media_type};base64,{data}")
    };
    Content::uri(uri, Some(media_type)).ok()
}

/// The contents of a message of the protocol, for a request to a model. A block that the framework does not know is left out.
pub(crate) fn message_contents(blocks: &Value) -> Result<Vec<Content>> {
    let blocks = match blocks {
        Value::Array(blocks) => blocks.as_slice(),
        block => std::slice::from_ref(block),
    };
    let mut contents = Vec::with_capacity(blocks.len());
    for block in blocks {
        if let Some(mut content) = message_content(block)? {
            content.raw = Raw::new(block.clone());
            contents.push(content);
        }
    }
    Ok(contents)
}

fn message_content(block: &Value) -> Result<Option<Content>> {
    let text = |key| text_of(block, key).unwrap_or_default();
    Ok(match text_of(block, "type") {
        Some("text") => Some(Content::text(text("text"))),
        Some("image" | "audio") => {
            let file = file(block, "data");
            Some(file.ok_or_else(|| wrong("The data of a file is not valid base64."))?)
        }
        Some("resource_link") => {
            let media_type = text_of(block, "mimeType").unwrap_or("application/json");
            Some(Content::uri(text("uri"), Some(media_type))?)
        }
        Some("resource") => {
            let content = block.get("resource").and_then(resource);
            content.map(|mut content| {
                if let Some(Value::Object(annotations)) = block.get("annotations") {
                    content.additional_properties.clone_from(annotations);
                }
                content
            })
        }
        Some("tool_use") => {
            let input = match block.get("input") {
                Some(Value::Object(input)) => input.clone(),
                _ => JsonMap::new(),
            };
            Some(Content::function_call(text("id"), text("name"), input))
        }
        Some("tool_result") => Some(tool_result(block)?),
        _ => None,
    })
}

fn tool_result(block: &Value) -> Result<Content> {
    let call_id = text_of(block, "toolUseId").unwrap_or_default();
    let contents = match block.get("content") {
        Some(contents) => message_contents(contents)?,
        None => Vec::new(),
    };
    let output = if contents.is_empty() {
        ToolOutput::Json(block.get("structuredContent").cloned().unwrap_or_default())
    } else {
        ToolOutput::from(contents)
    };
    let mut content = Content::function_result(call_id, output);
    if block.get("isError") == Some(&Value::Bool(true))
        && let Some(result) = content.as_function_result_mut()
    {
        result.exception = Some(String::new());
    }
    Ok(content)
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::Content, text)
}
