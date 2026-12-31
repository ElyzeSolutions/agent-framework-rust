//! Answers to approvals in the stored conversation.
//!
//! A message `{"accepted": true}` in place of a result would be read as a new decision when the client sends the conversation
//! again. So the real result takes its place.

use std::collections::HashMap;

use agent_framework_core::types::JsonMap;
use serde_json::Value;

use crate::json::{first_text, read_object};
use crate::messages::{CONFIRM, protocol_role};

const DECLINED: &str = "Changes declined.";

/// Replaces the answers for which there is a result. `results` has the text of the result for each id of a call.
pub(super) fn replace_answers(messages: &mut [JsonMap], results: &HashMap<String, String>) {
    let answers: Vec<_> = messages
        .iter()
        .enumerate()
        .filter_map(|(place, message)| Some((place, answer_in(message)?)))
        .collect();
    if answers.is_empty() {
        return;
    }
    let targets = questions(messages);
    for (place, (call_id, answer)) in answers {
        let text = results.get(&call_id).cloned().or_else(|| {
            let target = first_text(&answer, &["function_call_id"]);
            let target = target.or_else(|| targets.get(&call_id).cloned())?;
            if answer.get("accepted") == Some(&Value::Bool(true)) {
                results.get(&target).cloned()
            } else {
                Some(DECLINED.to_owned())
            }
        });
        if let (Some(text), Some(message)) = (text, messages.get_mut(place)) {
            message.insert("content".to_owned(), text.into());
        }
    }
}

fn answer_in(message: &JsonMap) -> Option<(String, JsonMap)> {
    if protocol_role(message.get("role")) != "tool" {
        return None;
    }
    let content = message
        .get("content")
        .filter(|content| content.is_string())?;
    let answer = read_object(content).filter(|answer| answer.contains_key("accepted"))?;
    let call_id = first_text(message, &["toolCallId", "tool_call_id"]);
    Some((call_id.unwrap_or_default(), answer))
}

/// For each question on the screen, the call that it is about.
fn questions(messages: &[JsonMap]) -> HashMap<String, String> {
    let calls = messages.iter().flat_map(|message| {
        let calls = message
            .get("tool_calls")
            .or_else(|| message.get("toolCalls"));
        calls.and_then(Value::as_array).into_iter().flatten()
    });
    calls
        .filter_map(|call| {
            let function = call.get("function")?;
            if function.get("name")? != CONFIRM {
                return None;
            }
            let arguments = read_object(function.get("arguments")?)?;
            let id = call.get("id")?.as_str()?.to_owned();
            Some((id, first_text(&arguments, &["function_call_id"])?))
        })
        .collect()
}
