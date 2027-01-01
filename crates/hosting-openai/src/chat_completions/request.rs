//! A request as a run.

use agent_framework_core::types::{JsonMap, Message};
use agent_framework_core::{ChatOptions, RunRequest};
use agent_framework_hosting::{HostError, HostResult};
use serde_json::Value;

use super::messages_from_chat_completions;
use crate::AllowedOptions;
use agent_framework_hosting::options::is_tool_choice;

/// The API allows no more texts that stop the model.
const MOST_STOPS: usize = 4;

/// What a request asks the agent to do.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct ChatCompletionsRun {
    /// The whole conversation.
    pub messages: Vec<Message>,
    /// The options that the program lets through.
    pub options: ChatOptions,
    /// Whether the caller wants chunks.
    pub stream: bool,
    /// Whether the caller wants the counts at the end of the chunks.
    pub include_usage: bool,
}

impl From<ChatCompletionsRun> for RunRequest {
    fn from(run: ChatCompletionsRun) -> Self {
        Self {
            options: run.options,
            ..Self::new(run.messages)
        }
    }
}

/// Turns the body of a request into a run.
///
/// The options come from the caller, so only the ones that `allowed` lets through reach the run. Messages with the role `system` or
/// `developer` are left out without [`AllowedOptions::trust_client_instructions`].
///
/// # Errors
///
/// A message or an option has a wrong form, or the caller wants more than one answer.
pub fn chat_completions_to_run(
    body: &JsonMap,
    allowed: &AllowedOptions,
) -> HostResult<ChatCompletionsRun> {
    let messages = messages_from_chat_completions(&allowed.messages_in(body, "messages"));
    let given = |field: &str| body.get(field).filter(|value| !value.is_null());
    check(&given)?;
    let has_new_limit = given("max_completion_tokens").is_some();
    let options = allowed.read(body, |field| match field {
        "messages" | "stream" | "stream_options" | "n" => None,
        // The older name of the same option.
        "max_tokens" if has_new_limit => None,
        "max_completion_tokens" => Some("max_tokens"),
        "parallel_tool_calls" => Some("allow_multiple_tool_calls"),
        other => Some(other),
    })?;
    let is_true = |value: Option<&Value>| value.and_then(Value::as_bool) == Some(true);
    let stream_options = given("stream_options");
    Ok(ChatCompletionsRun {
        messages: messages.map_err(|error| error.with_param("messages"))?,
        options,
        stream: is_true(given("stream")),
        include_usage: is_true(stream_options.and_then(|options| options.get("include_usage"))),
    })
}

fn check<'a>(given: &impl Fn(&str) -> Option<&'a Value>) -> HostResult<()> {
    let wrong = |field: &'static str, text: &str| {
        Err(HostError::invalid(format!("`{field}` {text}")).with_param(field))
    };
    if given("n").is_some_and(|count| count.as_u64() != Some(1)) {
        return wrong("n", "must be 1: an agent gives one answer");
    }
    let stops = given("stop").and_then(Value::as_array);
    if stops.is_some_and(|stops| stops.len() > MOST_STOPS) {
        return wrong("stop", "can have at most 4 texts");
    }
    if given("tool_choice").is_some_and(|choice| !is_tool_choice(choice)) {
        return wrong("tool_choice", "has a form that is not known");
    }
    Ok(())
}
