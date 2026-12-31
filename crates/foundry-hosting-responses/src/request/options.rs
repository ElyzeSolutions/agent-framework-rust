//! The options of a request.

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatOptions, ToolChoice, ToolMode};
use agent_framework_foundry_hosting::InvalidHostedRequest;
use agent_framework_hosting_openai::AllowedOptions;
use serde_json::{Map, Value, json};

/// What the host reads itself.
const FOR_THE_HOST: [&str; 10] = [
    "agent_reference",
    "agent_session_id",
    "background",
    "conversation",
    "input",
    "messages",
    "previous_response_id",
    "store",
    "stream",
    "stream_options",
];

fn refused(text: impl Into<String>) -> InvalidHostedRequest {
    InvalidHostedRequest::new(text.into())
}

/// Reads the settings of a request as options of a run. The names are the ones of the framework.
pub(super) fn read(body: &JsonMap) -> Result<ChatOptions, InvalidHostedRequest> {
    let fields = body
        .iter()
        .filter(|(name, value)| !value.is_null() && !FOR_THE_HOST.contains(&name.as_str()));
    let mut fields: JsonMap = fields
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    for (from, to) in [
        ("max_output_tokens", "max_tokens"),
        ("parallel_tool_calls", "allow_multiple_tool_calls"),
    ] {
        if let Some(value) = fields.remove(from) {
            if fields.get(to).is_some_and(|other| *other != value) {
                return Err(refused(format!("{from} conflicts with {to}.")));
            }
            fields.insert(to.to_owned(), value);
        }
    }
    let choice = fields.remove("tool_choice");
    let choice = choice.as_ref().map(tool_choice).transpose()?;
    if let Some(Value::Object(text)) = fields.get_mut("text")
        && let Some(format) = text.remove("format").filter(|format| !format.is_null())
    {
        let is_empty = text.is_empty();
        if is_empty {
            fields.remove("text");
        }
        let format = response_format(format);
        let given = fields.get("response_format");
        if given.is_some_and(|given| *given != format) {
            return Err(refused("text.format conflicts with response_format."));
        }
        fields.insert("response_format".to_owned(), format);
    }
    let options = AllowedOptions::all().read(&fields, |name| Some(name));
    let mut options = options.map_err(|error| refused(error.message.into_owned()))?;
    options.tool_choice = choice;
    Ok(options)
}

/// The protocol has the fields of a schema beside its type. The framework has them one level deeper.
fn response_format(format: Value) -> Value {
    match format {
        Value::Object(mut fields) if fields.get("type") == Some(&json!("json_schema")) => {
            fields.remove("type");
            json!({"type": "json_schema", "json_schema": fields})
        }
        other => other,
    }
}

/// A choice that the framework cannot say is an error. To leave it out would give the model more tools than the caller wants.
fn tool_choice(choice: &Value) -> Result<ToolChoice, InvalidHostedRequest> {
    let unknown = || {
        refused(
            "This tool_choice cannot be represented by ChatOptions; parse raw_request explicitly.",
        )
    };
    let empty = Map::new();
    let fields = choice.as_object().unwrap_or(&empty);
    let field = |key: &str| fields.get(key).and_then(Value::as_str);
    let mode = |name: Option<&str>| match name {
        Some("auto") => Ok(ToolChoice::AUTO),
        Some("none") => Ok(ToolChoice::NONE),
        Some("required") => Ok(ToolChoice::REQUIRED),
        _ => Err(unknown()),
    };
    if choice.is_string() {
        return mode(choice.as_str());
    }
    match field("type") {
        Some("function") => field("name").map(ToolChoice::function).ok_or_else(unknown),
        Some("allowed_tools") => {
            let base = mode(field("mode"))?;
            if base.mode == ToolMode::None {
                return Err(unknown());
            }
            let tools = fields.get("tools").and_then(Value::as_array);
            let names = tools.ok_or_else(unknown)?.iter().map(|tool| {
                let name = tool.get("name").and_then(Value::as_str);
                let is_function = tool.get("type") == Some(&json!("function"));
                name.filter(|_| is_function).ok_or_else(unknown)
            });
            Ok(base.only(names.collect::<Result<Vec<_>, _>>()?))
        }
        _ => Err(unknown()),
    }
}
