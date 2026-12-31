//! Reads a whole body.

use agent_framework_core::confirm_answer;
use agent_framework_core::types::{ChatResponse, Message, Raw, Result, Role};
use serde_json::Value;

use super::AnswerContext;
use super::contents::{self, field, text};
use super::errors::unreadable;
use super::facts;

/// Reads a whole body with a status of success.
///
/// # Errors
///
/// The body is not an answer of the Converse API. Or it has a call for this program, and a filter, a guardrail or a limit ended it.
pub fn read_body(body: &[u8], context: &AnswerContext) -> Result<ChatResponse> {
    let body: Value = serde_json::from_slice(body)
        .map_err(|error| unreadable("Bedrock converse response is not JSON.").with_source(error))?;
    if !body.is_object() {
        return Err(unreadable("Bedrock converse response must be a mapping."));
    }
    // An empty answer has an empty message. Without any output the body is something else, for example of a gateway.
    let output = field(&body, "output")
        .filter(|output| output.is_object())
        .ok_or_else(|| unreadable("Bedrock converse response has no output."))?;
    let message = field(output, "message").unwrap_or(&Value::Null);
    let blocks = field(message, "content").and_then(Value::as_array);
    let contents = contents::read(blocks.map_or(&[], Vec::as_slice))?;
    let mut answer = Message::new(Role::ASSISTANT, contents);
    answer.raw = Raw::new(message.clone());

    let mut response = ChatResponse::new(vec![answer]);
    let id = text(&body, "responseId").or_else(|| text(message, "id"));
    response.response_id = id.map(str::to_owned).or_else(|| context.request_id.clone());
    let model = text(&body, "modelId").or_else(|| text(output, "modelId"));
    response.model = Some(model.unwrap_or(&context.model).to_owned());
    let reason = field(output, "completionReason").or_else(|| field(&body, "stopReason"));
    response.finish_reason = facts::finish_reason(reason);
    let usage = field(&body, "usage").or_else(|| field(output, "usage"));
    response.usage_details = facts::usage(usage);
    response.raw = Raw::new(body);
    confirm_answer(response, true)
}
