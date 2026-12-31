//! Makes a request from what a caller gives to an agent.

use agent_framework_core::types::{ContentKind, Error, ErrorKind, JsonMap, Message, Result, Role};
use agent_framework_core::{ChatOptions, RunRequest as AgentRequest};
use serde_json::Value;

use super::{DurableRunRequest, write_options};
use crate::invalid;

/// Python takes these two from the options, too.
const TOOL_CALLS: &str = "enable_tool_calls";
const WAIT: &str = "wait_for_response";

impl DurableRunRequest {
    /// A request with these messages and options.
    ///
    /// Texts of a person go as one text with a line for each message, as in Python. When a message has something else, for example a
    /// picture, the answer to an approval or a text of the assistant, all messages go as they are.
    ///
    /// Two names in [`ChatOptions::extra`] are for the durable agent and not for its model: `enable_tool_calls` and
    /// `wait_for_response`, both `true` or `false`.
    ///
    /// # Errors
    ///
    /// The options have a tool: a function cannot travel to another program.
    pub fn compose(
        input: &[Message],
        mut options: ChatOptions,
        correlation_id: impl Into<String>,
    ) -> Result<Self> {
        let texts: Vec<_> = input.iter().map(Message::text).collect();
        let mut request = Self::new(texts.join("\n"), correlation_id)?;
        if !input.iter().all(is_plain) {
            let messages = input
                .iter()
                .map(|message| match serde_json::to_value(message) {
                    Ok(Value::Object(message)) => Ok(message),
                    Ok(_) => Err(invalid("A message must be a JSON object.")),
                    Err(error) => Err(Error::other(error)),
                });
            request.context_messages = Some(messages.collect::<Result<_>>()?);
        }
        request.enable_tool_calls = switch(&mut options.extra, TOOL_CALLS)?;
        request.wait_for_response = switch(&mut options.extra, WAIT)?;
        request.options = write_options(&options)?;
        request.response_format = options.response_format;
        Ok(request)
    }
}

/// Text alone. A picture beside a text must not get lost.
fn is_plain(message: &Message) -> bool {
    let is_text = |kind: &ContentKind| matches!(kind, ContentKind::Text(_));
    message.role == Role::USER
        && !message.contents.is_empty()
        && message.contents.iter().all(|part| is_text(&part.kind))
}

fn switch(options: &mut JsonMap, name: &str) -> Result<bool> {
    match options.remove(name) {
        None => Ok(true),
        Some(Value::Bool(value)) => Ok(value),
        Some(_) => Err(invalid(format!("The option {name} must be true or false."))),
    }
}

/// Some parts of a run are code of this program. The agent runs in another one, so they would have no effect. A limit or a check that
/// has no effect is worse than an error.
pub(crate) fn check_can_travel(request: &AgentRequest) -> Result<()> {
    let found = if !request.middleware.is_empty() {
        "Middleware"
    } else if request.limits.is_some() {
        "A limit"
    } else if request.compaction.strategy.is_some() {
        "A compaction"
    } else if request.late_messages.is_some() {
        "A source of late messages"
    } else {
        return Ok(());
    };
    let text =
        format!("{found} cannot travel to a durable agent. Give it to the agent on the worker.");
    Err(Error::new(ErrorKind::Unsupported, text))
}
