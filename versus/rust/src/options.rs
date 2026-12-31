//! The options of a scenario become the ones of the framework.

use std::time::Duration;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ChatOptions, ResponseFormat, Tool, ToolChoice};
use agent_framework_engine::LoopConfig;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Failure;

/// Reads the options of an agent or of a run. What the framework has no field for goes to the service as it is.
pub(crate) fn chat_options(given: &JsonMap) -> Result<ChatOptions, Failure> {
    let mut options = ChatOptions::default();
    for (name, value) in given {
        match name.as_str() {
            "model" => options.model = read(value)?,
            "temperature" => options.temperature = read(value)?,
            "top_p" => options.top_p = read(value)?,
            "max_tokens" => options.max_tokens = read(value)?,
            "metadata" => options.metadata = read(value)?,
            "store" => options.store = read(value)?,
            "conversation_id" => options.conversation_id = read(value)?,
            "allow_multiple_tool_calls" => options.allow_multiple_tool_calls = read(value)?,
            "tool_choice" => {
                let choice = ToolChoice::from_json(value);
                options.tool_choice = choice.map_err(|error| error.to_string())?;
            }
            "response_format" => {
                options.response_format = Some(ResponseFormat::Other(read(value)?));
            }
            "tools" => {
                let tools: Vec<JsonMap> = read(value)?;
                options.tools = tools.into_iter().map(Tool::service).collect();
            }
            _ => {
                options.extra.insert(name.clone(), value.clone());
            }
        }
    }
    Ok(options)
}

/// Changes the settings of the tool loop.
pub(crate) fn loop_config(given: &JsonMap, config: &mut LoopConfig) -> Result<(), Failure> {
    for (name, value) in given {
        let limits = config.limits.clone();
        match name.as_str() {
            "enabled" => config.is_enabled = read(value)?,
            "allow_concurrent_invocation" => config.is_parallel = read(value)?,
            "include_detailed_errors" => config.shows_errors_to_model = read(value)?,
            "terminate_on_unknown_calls" => config.stops_on_unknown_tool = read(value)?,
            "max_iterations" => config.limits = limits.with_model_calls(read(value)?),
            "max_function_calls" => config.limits = limits.with_tool_calls(read(value)?),
            "max_consecutive_errors_per_request" => {
                config.limits = limits.with_failed_batches(read(value)?);
            }
            "max_duration_seconds" => {
                config.limits = limits.with_time(Duration::from_secs_f64(read(value)?));
            }
            other => return Err(format!("the loop has no setting {other}")),
        }
    }
    Ok(())
}

pub(crate) fn read<T: DeserializeOwned>(value: &Value) -> Result<T, Failure> {
    T::deserialize(value).map_err(|error| format!("{error} in {value}"))
}
