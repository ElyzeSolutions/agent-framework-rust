//! The answers of a person to the questions of a workflow.

use crate::json::Json as _;
use agent_framework_core::types::{Content, JsonMap, Result};
use agent_framework_workflows::{DataValue, RequestInfo};
use serde_json::Value;

/// Finds the answers in the input of a request: the value for each id of a question. The input can be a text with the JSON.
#[must_use]
pub fn read_answers(input: &Value) -> Option<JsonMap> {
    let parsed: Value;
    let input = if let Value::String(text) = input {
        parsed = serde_json::from_str(text).ok()?;
        &parsed
    } else {
        input
    };
    let messages = input.as_array()?.iter();
    let messages = messages.filter(|item| item.at("type") == "message");
    let mut parts = messages
        .filter_map(|item| item.at("content").as_array())
        .flatten();
    parts.find_map(|part| {
        let answers = part.at("responses").as_object()?;
        (part.at("type") == "workflow_hil_response").then(|| answers.clone())
    })
}

/// The value for the executor that asked.
///
/// The screen puts a simple value into a field `response`. The answer to an approval request becomes a content with the call of the
/// question, so the caller cannot give another call.
///
/// # Errors
///
/// The question holds a content that cannot be read.
pub fn fit_answer(question: Option<&RequestInfo>, answer: Value) -> Result<DataValue> {
    let answer = match answer {
        Value::Object(mut fields) if fields.contains_key("response") => {
            fields.remove("response").unwrap_or_default()
        }
        other => other,
    };
    let content: Option<Content> = question.and_then(|question| question.data.get());
    if let Some(content) = content.filter(|content| content.as_approval_request().is_some()) {
        let approved = answer.as_bool().or_else(|| answer.at("approved").as_bool());
        // Only a real `true` is a yes.
        return Ok(DataValue::new(
            content.to_approval_response(approved.unwrap_or(false))?,
        ));
    }
    Ok(DataValue::json(answer))
}
