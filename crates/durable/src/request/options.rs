//! The options of a run, as they travel through the scheduler.

use agent_framework_core::types::{ContinuationToken, Error, JsonMap, Result};
use agent_framework_core::{ChatOptions, Instructions, ToolChoice};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::format;
use crate::invalid;

/// Reads the options. A name that the framework does not know is an option of one service.
pub(crate) fn read(options: &JsonMap) -> Result<ChatOptions> {
    let mut found = ChatOptions::default();
    for (name, value) in options {
        if !value.is_null() {
            set(&mut found, name, value)?;
        }
    }
    Ok(found)
}

fn set(options: &mut ChatOptions, name: &str, value: &Value) -> Result<()> {
    match name {
        "model" | "model_id" => options.model = Some(of(name, value)?),
        "instructions" => {
            options.instructions = Some(match value {
                Value::Array(parts) => Instructions::Parts(parts.clone()),
                other => Instructions::Text(of(name, other)?),
            });
        }
        "tools" if value.as_array().is_some_and(Vec::is_empty) => {}
        "tools" => return Err(no_tools()),
        "tool_choice" => options.tool_choice = ToolChoice::from_json(value)?,
        "allow_multiple_tool_calls" => {
            options.allow_multiple_tool_calls = Some(of(name, value)?);
        }
        "response_format" => options.response_format = Some(format::read_any(value.clone())?),
        "temperature" => options.temperature = Some(of(name, value)?),
        "top_p" => options.top_p = Some(of(name, value)?),
        "max_tokens" => options.max_tokens = Some(of(name, value)?),
        "stop" => {
            options.stop = Some(match value {
                Value::String(text) => vec![text.clone()],
                other => of(name, other)?,
            });
        }
        "seed" => options.seed = Some(of(name, value)?),
        "logit_bias" => options.logit_bias = of(name, value)?,
        "frequency_penalty" => options.frequency_penalty = Some(of(name, value)?),
        "presence_penalty" => options.presence_penalty = Some(of(name, value)?),
        "metadata" => options.metadata = of(name, value)?,
        "user" => options.user = Some(of(name, value)?),
        "store" => options.store = Some(of(name, value)?),
        "conversation_id" => options.conversation_id = Some(of(name, value)?),
        "continuation_token" => {
            options.continuation_token = Some(ContinuationToken(of(name, value)?));
        }
        "additional_properties" => options.additional_properties = of(name, value)?,
        _ => {
            options.extra.insert(name.to_owned(), value.clone());
        }
    }
    Ok(())
}

/// The value can be private, so the error has only the name.
fn of<T: DeserializeOwned>(name: &str, value: &Value) -> Result<T> {
    T::deserialize(value).map_err(|_| invalid(format!("The option {name} has a wrong value.")))
}

fn no_tools() -> Error {
    invalid("A tool cannot travel to a durable agent. Give it to the agent on the worker.")
}

/// Writes the options. The form of the answer has its own place in a request, so it is not here.
///
/// # Errors
///
/// The options have a tool.
pub(crate) fn write(options: &ChatOptions) -> Result<JsonMap> {
    // Without `..`, so that nobody forgets a new field.
    let ChatOptions {
        model,
        instructions,
        tools,
        tool_choice,
        allow_multiple_tool_calls,
        response_format: _,
        temperature,
        top_p,
        max_tokens,
        stop,
        seed,
        logit_bias,
        frequency_penalty,
        presence_penalty,
        metadata,
        user,
        store,
        conversation_id,
        continuation_token,
        extra,
        additional_properties,
    } = options;
    if !tools.is_empty() {
        return Err(no_tools());
    }
    let map = |map: &JsonMap| (!map.is_empty()).then(|| map.clone());
    let instructions = instructions
        .as_ref()
        .map(|instructions| match instructions {
            Instructions::Text(text) => json!(text),
            Instructions::Parts(parts) => json!(parts),
        });
    let known = json!({
        "model": model,
        "instructions": instructions,
        "tool_choice": tool_choice.as_ref().map(ToolChoice::to_json),
        "allow_multiple_tool_calls": allow_multiple_tool_calls,
        "temperature": temperature,
        "top_p": top_p,
        "max_tokens": max_tokens,
        "stop": stop,
        "seed": seed,
        "logit_bias": (!logit_bias.is_empty()).then_some(logit_bias),
        "frequency_penalty": frequency_penalty,
        "presence_penalty": presence_penalty,
        "metadata": map(metadata),
        "user": user,
        "store": store,
        "conversation_id": conversation_id,
        "continuation_token": continuation_token,
        "additional_properties": map(additional_properties),
    });
    let mut found = extra.clone();
    if let Value::Object(known) = known {
        found.extend(known.into_iter().filter(|(_, value)| !value.is_null()));
    }
    Ok(found)
}
