//! Options of a request become the fields of the body.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, ResponseFormat, ToolChoice, ToolMode};
use serde_json::{Value, json};

use crate::request::format::{only_schema, typed};
use crate::request::item::not_empty;
use crate::request::options::set;
use crate::request::tools::mode_name;
use crate::request::wrong;

/// Keys of open options that are not fields of this API, or that the client writes itself.
const NOT_FIELDS: [&str; 11] = [
    "continuation_token",
    "conversation_id",
    "extra_body",
    "extra_headers",
    "extra_query",
    "instructions",
    "messages",
    "response_format",
    "stream",
    "timeout",
    "tools",
];

/// All fields besides the messages, the tools and the form of the answer.
pub(super) fn fields(options: &ChatOptions, default_model: Option<&str>) -> JsonMap {
    let open = options.extra.iter();
    let open = open.filter(|(key, value)| !value.is_null() && !NOT_FIELDS.contains(&key.as_str()));
    let mut fields: JsonMap = open
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (old, new) in [
        ("allow_multiple_tool_calls", "parallel_tool_calls"),
        ("max_tokens", "max_completion_tokens"),
    ] {
        if let Some(value) = fields.remove(old) {
            fields.insert(new.to_owned(), value);
        }
    }
    let model = not_empty(options.model.as_deref()).or(default_model);
    let has_open_model = fields.get("model").is_some_and(|model| model != "");
    if !has_open_model || options.model.is_some() {
        fields.remove("model");
        set(&mut fields, "model", not_empty(model));
    }
    let parallel = options.allow_multiple_tool_calls;
    set(&mut fields, "parallel_tool_calls", parallel);
    set(&mut fields, "temperature", options.temperature);
    set(&mut fields, "top_p", options.top_p);
    set(&mut fields, "max_completion_tokens", options.max_tokens);
    set(&mut fields, "stop", options.stop.clone());
    set(&mut fields, "seed", options.seed);
    set(&mut fields, "frequency_penalty", options.frequency_penalty);
    set(&mut fields, "presence_penalty", options.presence_penalty);
    set(&mut fields, "user", options.user.as_deref());
    set(&mut fields, "store", options.store);
    if !options.metadata.is_empty() {
        set(&mut fields, "metadata", Some(options.metadata.clone()));
    }
    if !options.logit_bias.is_empty() {
        let bias = options.logit_bias.iter();
        let bias: JsonMap = bias
            .map(|(key, bias)| (key.clone(), number(*bias)))
            .collect();
        set(&mut fields, "logit_bias", Some(bias));
    }
    fields
}

/// The service takes only whole numbers here, and it refuses `5.0`.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the check before says that the number is whole and small"
)]
fn number(bias: f64) -> Value {
    if bias.fract() == 0.0 && bias.abs() < 1e9 {
        (bias as i64).into()
    } else {
        bias.into()
    }
}

/// A choice between tools means nothing without tools, and the service refuses it.
///
/// `listed`: the allowed tools, for a service that has a field for them. `None`: there is no list, or only these tools go out.
pub(super) fn add_choice(
    fields: &mut JsonMap,
    choice: Option<&ToolChoice>,
    listed: Option<Vec<Value>>,
    has_tools: bool,
) {
    if !has_tools {
        fields.remove("parallel_tool_calls");
        fields.remove("tool_choice");
        return;
    }
    let Some(choice) = choice else { return };
    let mode = mode_name(choice.mode());
    let choice = match (choice.function_name(), listed) {
        (Some(name), _) => json!({"type": "function", "function": {"name": name}}),
        (None, Some(tools)) if tools.is_empty() => mode_name(ToolMode::None).into(),
        (None, Some(tools)) => {
            json!({"type": "allowed_tools", "allowed_tools": {"mode": mode, "tools": tools}})
        }
        (None, None) => mode.into(),
    };
    fields.insert("tool_choice".to_owned(), choice);
}

/// The form of the answer: the field `response_format`.
pub(super) fn add_format(options: &ChatOptions, fields: &mut JsonMap) -> Result<()> {
    let open = options.extra.get("response_format");
    let format = match (&options.response_format, open) {
        (Some(ResponseFormat::Other(map)), _) | (None, Some(Value::Object(map))) => {
            open_format(map)
        }
        (Some(format), _) => nested(typed(format)?),
        (None, None | Some(Value::Null)) => return Ok(()),
        (None, Some(_)) => return Err(wrong("response_format must be a mapping.")),
    };
    fields.insert("response_format".to_owned(), format);
    Ok(())
}

/// An open form: the one of this API, or only a JSON schema.
fn open_format(format: &JsonMap) -> Value {
    const SCHEMA_KEYS: [&str; 6] = ["properties", "anyOf", "oneOf", "allOf", "$ref", "$defs"];
    let is_schema = match format.get("type").filter(|kind| !kind.is_null()) {
        None => SCHEMA_KEYS.iter().any(|key| format.contains_key(*key)),
        Some(kind) => matches!(
            kind.as_str(),
            Some("object" | "array" | "string" | "number" | "integer" | "boolean" | "null")
        ),
    };
    if is_schema {
        nested(only_schema(format))
    } else {
        format.clone().into()
    }
}

/// The Responses API has the name and the schema beside the type. Here they are one level deeper.
fn nested(format: Value) -> Value {
    match format {
        Value::Object(mut format) if format.contains_key("schema") => {
            format.remove("type");
            json!({"type": "json_schema", "json_schema": format})
        }
        format => format,
    }
}
