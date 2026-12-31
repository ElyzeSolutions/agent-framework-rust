//! The blocks of a message become contents.

use agent_framework_core::types::{
    Annotation, Arguments, Content, FunctionResult, Letters, Raw, ReasoningContent, Result,
    spaced_json, with_property,
};
use serde_json::{Value, json};
use uuid::Uuid;

use super::errors::unreadable;
use crate::{NAMESPACE, OLD_REDACTED, REDACTED};

/// Reads the blocks. One that this version does not know is left out.
pub(super) fn read(blocks: &[Value]) -> Result<Vec<Content>> {
    let mut out = Vec::new();
    for block in blocks {
        if let Some(mut content) = content(block)? {
            content.raw = Raw::new(block.clone());
            out.push(content);
        } else {
            let names: Vec<_> = block
                .as_object()
                .into_iter()
                .flat_map(|it| it.keys())
                .collect();
            tracing::debug!(
                ?names,
                "a block of Bedrock has no form here and is left out"
            );
        }
    }
    Ok(out)
}

fn content(block: &Value) -> Result<Option<Content>> {
    if let Some(text) = text(block, "text") {
        return Ok((!text.is_empty()).then(|| Content::text(text)));
    }
    if let Some(json) = field(block, "json") {
        return Ok(Some(Content::text(spaced_json(
            json,
            Letters::Unicode,
            false,
        ))));
    }
    if let Some(cited) = field(block, "citationsContent") {
        return Ok(Some(cited_text(cited)));
    }
    if let Some(reasoning) = field(block, "reasoningContent") {
        return Ok(read_reasoning(reasoning));
    }
    if let Some(call) = field(block, "toolUse") {
        let name = tool_name(call)?;
        let arguments = match field(call, "input") {
            Some(Value::Object(map)) => Arguments::Map(map.clone()),
            Some(Value::String(text)) => Arguments::Text(text.clone()),
            Some(other) => Arguments::Text(other.to_string()),
            None => Arguments::Text(String::new()),
        };
        return Ok(Some(Content::function_call(call_id(call), name, arguments)));
    }
    Ok(field(block, "toolResult").map(tool_result))
}

fn read_reasoning(reasoning: &Value) -> Option<Content> {
    if let Some(sealed) = text(reasoning, "redactedContent") {
        return Some(redacted_reasoning(reasoning_id(), sealed.to_owned()));
    }
    let said = field(reasoning, "reasoningText")?;
    let body = ReasoningContent {
        id: Some(reasoning_id()),
        text: Some(text(said, "text").unwrap_or_default().to_owned()),
        protected_data: text(said, "signature").map(str::to_owned),
        ..ReasoningContent::default()
    };
    Some(body.into())
}

/// Reasoning that only the service can read. `data` is base64.
pub(super) fn redacted_reasoning(id: String, data: String) -> Content {
    let mut content = Content::from(ReasoningContent {
        id: Some(id),
        protected_data: Some(data),
        ..ReasoningContent::default()
    });
    let none = &content.additional_properties;
    content.additional_properties = with_property(none, NAMESPACE, REDACTED, true);
    // Older readers of a saved conversation look only at this one.
    content.with_property(OLD_REDACTED, true)
}

/// Each block has its own id, so two blocks never become one. A number would do for one answer, but a run joins many answers.
pub(super) fn reasoning_id() -> String {
    format!("reasoning-{}", Uuid::new_v4().simple())
}

pub(super) fn tool_name(call: &Value) -> Result<&str> {
    let name = text(call, "name").filter(|name| !name.is_empty());
    name.ok_or_else(|| unreadable("Bedrock response missing required tool name in toolUse block."))
}

/// The id of a call or of a result, or a new one.
pub(super) fn call_id(block: &Value) -> String {
    let id = text(block, "toolUseId").filter(|id| !id.is_empty());
    id.map_or_else(
        || format!("tool-call-{}", Uuid::new_v4().simple()),
        str::to_owned,
    )
}

fn tool_result(result: &Value) -> Content {
    let status = text(result, "status").unwrap_or("success");
    let status = status.to_ascii_lowercase();
    let value = tool_value(field(result, "content"));
    let output = agent_framework_core::types::ToolOutput::from(value);
    let mut out = FunctionResult::new(call_id(result), output.into_contents());
    if !matches!(status.as_str(), "success" | "ok") {
        out.exception = Some(format!("Bedrock tool result status: {status}"));
    }
    out.into()
}

/// The value of a result: the only part, or a list of the parts.
fn tool_value(content: Option<&Value>) -> Value {
    let value = |part: &Value| match (text(part, "text"), part.get("json")) {
        (Some(text), _) => text.into(),
        (None, Some(json)) => json.clone(),
        (None, None) => part.clone(),
    };
    match content {
        None => Value::Null,
        Some(Value::Array(parts)) => match parts.as_slice() {
            [] => Value::Null,
            [part] => value(part),
            parts => parts.iter().map(value).collect(),
        },
        Some(part) => value(part),
    }
}

/// A text of the model with its sources.
fn cited_text(cited: &Value) -> Content {
    let list = |key: &str| {
        field(cited, key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
    };
    let said: String = list("content")
        .filter_map(|part| text(part, "text"))
        .collect();
    list("citations").fold(Content::text(said), |content, source| {
        content.with_annotation(citation(source))
    })
}

/// One source.
pub(super) fn citation(source: &Value) -> Annotation {
    let mut out = Annotation::citation();
    if let Some(title) = text(source, "title") {
        out = out.with("title", title);
    }
    let location = field(source, "location");
    if let Some(url) = location.and_then(|it| text(field(it, "web")?, "url")) {
        out = out.with("url", url);
    }
    let parts = field(source, "sourceContent").and_then(Value::as_array);
    let parts = parts.into_iter().flatten();
    let snippet: String = parts.filter_map(|part| text(part, "text")).collect();
    if !snippet.is_empty() {
        out = out.with("snippet", snippet);
    }
    match location {
        Some(location) => out.with(
            "additional_properties",
            json!({NAMESPACE: {"location": location}}),
        ),
        None => out,
    }
}

/// A field that is there and is not `null`.
pub(super) fn field<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|value| !value.is_null())
}

pub(super) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key)?.as_str()
}
