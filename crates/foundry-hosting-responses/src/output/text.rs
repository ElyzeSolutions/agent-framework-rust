//! Values as text.

use agent_framework_core::types::{Arguments, Content, Letters, ToolOutput, spaced_json};
use serde_json::Value;

/// A text stays, nothing is an empty text, and each other value becomes JSON.
pub(crate) fn text_of(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(value) => spaced_json(value, Letters::Ascii, false),
    }
}

pub(crate) fn arguments_text(arguments: Option<&Arguments>) -> String {
    match arguments {
        None => String::new(),
        Some(Arguments::Text(text)) => text.clone(),
        Some(Arguments::Map(map)) => {
            spaced_json(&Value::Object(map.clone()), Letters::Ascii, false)
        }
    }
}

/// The text of a part of the result of a tool of an MCP server.
fn mcp_text(value: &Value) -> Option<&str> {
    match value {
        Value::String(text) => Some(text),
        Value::Object(map) => {
            let is_text = map.get("type").and_then(Value::as_str) == Some("text") || map.len() == 1;
            map.get("text").filter(|_| is_text)?.as_str()
        }
        _ => None,
    }
}

fn json_of(output: &ToolOutput) -> Value {
    match output {
        ToolOutput::Json(value) => value.clone(),
        ToolOutput::Content(content) => Value::Object(content.to_json()),
        ToolOutput::List(items) => items.iter().map(json_of).collect(),
    }
}

/// The output of a tool of an MCP server as one text. Only texts are joined. Anything else becomes JSON, so that nothing is lost.
pub(crate) fn mcp_output(output: Option<&ToolOutput>) -> String {
    let content_text = |content: &Content| content.as_text().map(str::to_owned);
    match output {
        None => String::new(),
        Some(ToolOutput::Content(content)) => content_text(content)
            .unwrap_or_else(|| text_of(Some(&Value::Object(content.to_json())))),
        Some(ToolOutput::Json(Value::Array(items))) => {
            let texts: Option<String> = items.iter().map(mcp_text).collect();
            texts.unwrap_or_else(|| text_of(Some(&Value::Array(items.clone()))))
        }
        Some(ToolOutput::Json(value)) => {
            mcp_text(value).map_or_else(|| text_of(Some(value)), str::to_owned)
        }
        Some(ToolOutput::List(items)) => {
            let text = |item: &ToolOutput| match item {
                ToolOutput::Content(content) => content_text(content),
                ToolOutput::Json(value) => mcp_text(value).map(str::to_owned),
                ToolOutput::List(_) => None,
            };
            let texts: Option<String> = items.iter().map(text).collect();
            texts.unwrap_or_else(|| text_of(Some(&items.iter().map(json_of).collect())))
        }
    }
}
