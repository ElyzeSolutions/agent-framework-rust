//! Checks the body of a request before anything starts.

use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use super::refusal::Refusal;
use crate::convert::text;
use crate::ids;

const MOST_NOTES: usize = 16;
const LONGEST_KEY: usize = 64;
const LONGEST_VALUE: usize = 512;

/// The forms that a field can have.
#[derive(Clone, Copy)]
enum Form {
    Text,
    Flag,
    Number,
    Count,
    List,
    Object,
    TextOrList,
    TextOrObject,
}

/// The fields with their forms. A field that is not here goes through: the rule for extra fields decides.
const FIELDS: [(&str, Form); 21] = [
    ("model", Form::Text),
    ("input", Form::TextOrList),
    ("instructions", Form::Text),
    ("previous_response_id", Form::Text),
    ("conversation", Form::TextOrObject),
    ("store", Form::Flag),
    ("stream", Form::Flag),
    ("background", Form::Flag),
    ("parallel_tool_calls", Form::Flag),
    ("temperature", Form::Number),
    ("top_p", Form::Number),
    ("max_output_tokens", Form::Count),
    ("max_tool_calls", Form::Count),
    ("metadata", Form::Object),
    ("stream_options", Form::Object),
    ("reasoning", Form::Object),
    ("text", Form::Object),
    ("tools", Form::List),
    ("tool_choice", Form::TextOrObject),
    ("user", Form::Text),
    ("agent_session_id", Form::Text),
];

impl Form {
    fn fits(self, value: &Value) -> bool {
        match self {
            Self::Text => value.is_string(),
            Self::Flag => value.is_boolean(),
            Self::Number => value.is_number(),
            Self::Count => value.is_u64(),
            Self::List => value.is_array(),
            Self::Object => value.is_object(),
            Self::TextOrList => value.is_string() || value.is_array(),
            Self::TextOrObject => value.is_string() || value.is_object(),
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Text => "a string",
            Self::Flag => "a boolean",
            Self::Number => "a number",
            Self::Count => "a non-negative integer",
            Self::List => "an array",
            Self::Object => "an object",
            Self::TextOrList => "a string or an array",
            Self::TextOrObject => "a string or an object",
        }
    }
}

fn invalid(message: impl Into<std::borrow::Cow<'static, str>>, param: &'static str) -> Refusal {
    Refusal::wrong("invalid_request", message).of(param)
}

/// Checks the body and gives its fields.
pub(super) fn body(value: Value) -> Result<JsonMap, Refusal> {
    let Value::Object(body) = value else {
        let text = "request body must be a JSON object";
        return Err(Refusal::wrong("invalid_request", text));
    };
    named_ids(&body)?;
    forms(&body)?;
    if is_set(&body, "background") && body.get("store") == Some(&Value::Bool(false)) {
        let text = "background=true requires store=true";
        return Err(Refusal::wrong("unsupported_parameter", text).of("background"));
    }
    if has(&body, "stream_options") && !is_set(&body, "stream") {
        let text = "stream_options requires stream=true";
        return Err(Refusal::wrong("invalid_mode", text).of("stream"));
    }
    if let Some(metadata) = body.get("metadata").and_then(Value::as_object) {
        notes(metadata)?;
    }
    let previous = text(&body, "previous_response_id").filter(|id| !id.is_empty());
    if previous.is_some_and(|id| !ids::is_response_id(id)) {
        let refusal = Refusal::wrong("invalid_parameters", "Malformed identifier.");
        return Err(refusal.of("previous_response_id"));
    }
    Ok(body)
}

fn has(body: &JsonMap, name: &str) -> bool {
    body.get(name).is_some_and(|value| !value.is_null())
}

/// True when the flag is there and says yes.
pub(super) fn is_set(body: &JsonMap, name: &str) -> bool {
    body.get(name) == Some(&Value::Bool(true))
}

fn forms(body: &JsonMap) -> Result<(), Refusal> {
    let mut mistakes = Vec::new();
    let mut add = |message: String, param: String| {
        mistakes.push(json!({"code": "invalid_value", "message": message, "param": param}));
    };
    for (name, form) in FIELDS {
        let value = body.get(name).filter(|value| !value.is_null());
        if value.is_some_and(|value| !form.fits(value)) {
            add(format!("Expected {}.", form.name()), format!("$.{name}"));
        }
    }
    let conversation = body.get("conversation").and_then(Value::as_object);
    if conversation.is_some_and(|it| text(it, "id").is_none_or(str::is_empty)) {
        add(
            "Expected a non-empty string.".to_owned(),
            "$.conversation.id".to_owned(),
        );
    }
    let items = body.get("input").and_then(Value::as_array);
    for (index, item) in items.into_iter().flatten().enumerate() {
        let kind = item.get("type");
        let is_item = item.is_object() && kind.is_none_or(Value::is_string);
        if !is_item {
            let text = "Expected an input item with a type.".to_owned();
            add(text, format!("$.input[{index}]"));
            // One is enough: the list can be long.
            break;
        }
    }
    if mistakes.is_empty() {
        return Ok(());
    }
    let text = "request body failed schema validation";
    Err(Refusal::wrong("invalid_request", text).with_details(mistakes))
}

fn notes(metadata: &JsonMap) -> Result<(), Refusal> {
    if metadata.len() > MOST_NOTES {
        let text = format!("metadata must have at most {MOST_NOTES} key-value pairs");
        return Err(invalid(text, "metadata"));
    }
    for (key, value) in metadata {
        if key.chars().count() > LONGEST_KEY {
            let start: String = key.chars().take(LONGEST_KEY).collect();
            let text = format!(
                "metadata key '{start}...' exceeds maximum length of {LONGEST_KEY} characters"
            );
            return Err(invalid(text, "metadata"));
        }
        let Some(value) = value.as_str() else {
            let text = format!("metadata value for key '{key}' must be a string");
            return Err(invalid(text, "metadata"));
        };
        if value.chars().count() > LONGEST_VALUE {
            let text = format!(
                "metadata value for key '{key}' exceeds maximum length of {LONGEST_VALUE} characters"
            );
            return Err(invalid(text, "metadata"));
        }
    }
    Ok(())
}

fn named_ids(body: &JsonMap) -> Result<(), Refusal> {
    if let Some(id) = body.get("response_id").filter(|id| !id.is_null()) {
        let id = id.as_str().map(str::trim).filter(|id| !id.is_empty());
        let id =
            id.ok_or_else(|| invalid("response_id must be a non-empty string", "response_id"))?;
        response_id(id)?;
    }
    let Some(agent) = body.get("agent_reference").filter(|it| !it.is_null()) else {
        return Ok(());
    };
    let Some(agent) = agent.as_object() else {
        let text = "agent_reference must be an object";
        return Err(invalid(text, "agent_reference"));
    };
    if text(agent, "type") != Some("agent_reference") {
        let text = "agent_reference.type must be 'agent_reference'";
        return Err(invalid(text, "agent_reference.type"));
    }
    if text(agent, "name").is_none_or(|name| name.trim().is_empty()) {
        let text = "agent_reference.name must be a non-empty string";
        return Err(invalid(text, "agent_reference.name"));
    }
    Ok(())
}

/// Checks the id for a new answer.
pub(super) fn response_id(id: &str) -> Result<(), Refusal> {
    if ids::is_response_id(id) {
        return Ok(());
    }
    let text = "response_id must be in format caresp_<18-char partition key><32-char alphanumeric entropy>";
    Err(invalid(text, "response_id"))
}
