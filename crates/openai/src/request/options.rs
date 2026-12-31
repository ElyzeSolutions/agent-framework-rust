//! Options of a request become the fields of the body.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{ChatOptions, ToolChoice};
use serde_json::Value;

use super::item::not_empty;
use super::search::wrong;

const ENCRYPTED: &str = "reasoning.encrypted_content";

/// Keys of open options that are not fields of this API, or that the client writes itself.
const NOT_FIELDS: [&str; 17] = [
    "continuation_token",
    "conversation_id",
    "extra_body",
    "extra_headers",
    "extra_query",
    "frequency_penalty",
    "input",
    "logit_bias",
    "messages",
    "presence_penalty",
    "response_format",
    "seed",
    "stop",
    "stream",
    "timeout",
    "tools",
    "type",
];

/// The id of the conversation that the service keeps. Without one, the request must hold the whole conversation.
///
/// The option `store` says nothing about it: it is about the answer, not about the past.
pub(crate) fn stored_conversation(options: &ChatOptions) -> Option<&str> {
    let extra = |key: &str| options.extra.get(key);
    let conversation = extra("conversation");
    let conversation =
        conversation.and_then(|value| value.as_str().or_else(|| value.get("id")?.as_str()));
    [
        conversation_id(options),
        extra("previous_response_id").and_then(Value::as_str),
        conversation,
    ]
    .into_iter()
    .find_map(not_empty)
}

fn conversation_id(options: &ChatOptions) -> Option<&str> {
    let open = || options.extra.get("conversation_id")?.as_str();
    options.conversation_id.as_deref().or_else(open)
}

/// All fields besides the messages, the instructions, the tools and the form of the answer.
pub(super) fn fields(options: &ChatOptions, default_model: Option<&str>) -> Result<JsonMap> {
    let open = options.extra.iter();
    let open = open.filter(|(key, value)| !value.is_null() && !NOT_FIELDS.contains(&key.as_str()));
    let mut fields: JsonMap = open
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    for (old, new) in [
        ("allow_multiple_tool_calls", "parallel_tool_calls"),
        ("max_tokens", "max_output_tokens"),
    ] {
        if let Some(value) = fields.remove(old) {
            fields.insert(new.to_owned(), value);
        }
    }
    let model = not_empty(options.model.as_deref()).or(default_model);
    if !fields.contains_key("model") || options.model.is_some() {
        set(&mut fields, "model", not_empty(model));
    }
    set(
        &mut fields,
        "parallel_tool_calls",
        options.allow_multiple_tool_calls,
    );
    set(&mut fields, "temperature", options.temperature);
    set(&mut fields, "top_p", options.top_p);
    set(&mut fields, "max_output_tokens", options.max_tokens);
    set(&mut fields, "user", options.user.as_deref());
    set(&mut fields, "store", options.store);
    if !options.metadata.is_empty() {
        set(&mut fields, "metadata", Some(options.metadata.clone()));
    }
    if stored_conversation(options).is_none() {
        ask_for_encrypted_reasoning(&mut fields)?;
    }
    if let Some(id) = not_empty(conversation_id(options)) {
        let field = if id.starts_with("conv_") {
            "conversation"
        } else {
            "previous_response_id"
        };
        set(&mut fields, field, Some(id));
    }
    Ok(fields)
}

pub(crate) fn set(fields: &mut JsonMap, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        fields.insert(key.to_owned(), value.into());
    }
}

/// Without it, the next request could not send the reasoning back.
fn ask_for_encrypted_reasoning(fields: &mut JsonMap) -> Result<()> {
    let include = fields
        .entry("include")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Value::Array(include) = include else {
        return Err(wrong("include must be a list."));
    };
    if !include.iter().any(|item| item == ENCRYPTED) {
        include.push(ENCRYPTED.into());
    }
    Ok(())
}

/// A choice between tools means nothing without tools, and the service refuses it.
pub(super) fn add_choice(
    fields: &mut JsonMap,
    choice: Option<&ToolChoice>,
    has_tools: bool,
) -> Result<()> {
    if !has_tools {
        fields.remove("parallel_tool_calls");
        fields.remove("tool_choice");
    } else if let Some(choice) = choice {
        fields.insert("tool_choice".to_owned(), super::tools::choice(choice)?);
    }
    Ok(())
}
