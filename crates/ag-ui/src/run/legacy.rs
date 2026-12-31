//! Old clients answer an approval with a message of the tool: `{"accepted": true}` under the id of the call.
//!
//! An id of a call can come again, so it names a question only when exactly one fits. Then the answer becomes a normal one.

use std::collections::{BTreeSet, HashMap};

use agent_framework_core::types::{FunctionCall, JsonMap};
use serde_json::{Value, json};

use super::history::Turn;
use super::payload::{INVALID, canonical};
use crate::approvals::{Approval, ApprovalStatus, ApprovalStore, ApprovalThread};
use crate::json::{first_text, is_filled, read_object, text_of};
use crate::messages::{CONFIRM, Sourced};
use crate::resume::ResumeProblem;

/// The questions about the calls with one id.
#[derive(Default)]
struct Known<'a> {
    count: usize,
    /// The oldest one that a person can answer here.
    open: Option<&'a Approval>,
}

/// Takes the old answers out of the messages. Nothing: there is none.
pub(super) fn take_answers(
    turn: &mut Turn,
    store: &ApprovalStore,
    thread: &ApprovalThread,
) -> Result<Option<Value>, ResumeProblem> {
    let start = turn
        .messages
        .iter()
        .rposition(|read| lower_role(&read.message) != "tool")
        .map_or(0, |last| last + 1);
    let answers: Vec<_> = turn
        .messages
        .iter()
        .enumerate()
        .skip(start)
        .filter_map(|(place, read)| Some((place, answer_in(&read.message)?)))
        .collect();
    if answers.is_empty() {
        return Ok(None);
    }
    let approvals = store.of_thread(thread);
    let calls = match &turn.whole {
        Some(whole) => latest_calls(whole.iter()),
        None => latest_calls(turn.messages.iter().map(|read| &read.message)),
    };
    // One client can send very many answers, so each one must find its question at once.
    let mut known: HashMap<&str, Known<'_>> = HashMap::new();
    for approval in &approvals {
        let known = known.entry(&approval.question.call_id).or_default();
        known.count += 1;
        let is_open = approval.status == ApprovalStatus::Pending;
        if known.open.is_none() && is_open && approval.question.server_label.is_none() {
            known.open = Some(approval);
        }
    }
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    let mut taken = BTreeSet::new();
    let mut problem = None;
    for (place, (call_id, payload)) in answers {
        let shown = calls.get(&call_id);
        if matches!(shown, Some(None)) {
            // It answers the question on the screen, not the call.
            continue;
        }
        let Some(Known {
            count,
            open: Some(first),
        }) = known.get(call_id.as_str())
        else {
            continue;
        };
        taken.insert(place);
        let question = &first.question;
        let is_same = shown
            .and_then(Option::as_ref)
            .is_some_and(|(name, arguments)| {
                *name == question.name && *arguments == question.arguments
            });
        let text = if !is_same {
            "does not match the pending tool operation. Retry with the canonical approval interrupt id."
        } else if *count != 1 {
            "does not identify exactly one retained pending local occurrence. Retry with the canonical approval \
             interrupt id."
        } else if first.active_id != question.interrupt_id {
            "cannot answer a replacement approval. Retry with the current canonical approval interrupt id."
        } else if !seen.insert(first.active_id.clone()) {
            problem = Some(format!(
                "Legacy AG-UI tool-message approval repeats call_id '{call_id}'. Retry with one canonical resume entry."
            ));
            continue;
        } else {
            entries.push(
                json!({"interruptId": first.active_id, "status": "resolved", "payload": payload}),
            );
            tracing::warn!(
                "Translated a legacy AG-UI tool-message approval for call_id={call_id} to interrupt id={}; clients must \
                 send canonical resume entries because this compatibility path will be removed.",
                first.active_id
            );
            continue;
        };
        problem = Some(format!(
            "Legacy AG-UI tool-message approval call_id '{call_id}' {text}"
        ));
    }
    if let Some(message) = problem {
        return Err(ResumeProblem {
            message,
            code: INVALID,
        });
    }
    if taken.is_empty() {
        return Ok(None);
    }
    let messages = std::mem::take(&mut turn.messages).into_iter().enumerate();
    let rest = messages.filter(|(place, _)| !taken.contains(place));
    turn.messages = rest
        .map(|(_, message): (usize, Sourced<JsonMap>)| message)
        .collect();
    Ok(Some(Value::Array(entries)))
}

fn lower_role(message: &JsonMap) -> String {
    message
        .get("role")
        .map_or_else(String::new, text_of)
        .to_lowercase()
}

/// The id of the call and the answer, when the message has the old form.
fn answer_in(message: &JsonMap) -> Option<(String, JsonMap)> {
    let names = ["tool_call_id", "toolCallId", "actionExecutionId"];
    let call_id = first_text(message, &names)?;
    let content = message.get("content").filter(|content| !content.is_null());
    let payload = read_object(content.or_else(|| message.get("result"))?)?;
    payload
        .contains_key("accepted")
        .then_some((call_id, payload))
}

/// The name and the arguments of the last call with each id. Nothing stands for the question on the screen.
fn latest_calls<'a>(
    messages: impl Iterator<Item = &'a JsonMap>,
) -> HashMap<String, Option<(String, String)>> {
    let mut latest = HashMap::new();
    for message in messages.filter(|message| lower_role(message) == "assistant") {
        let calls = ["tool_calls", "toolCalls"]
            .iter()
            .filter_map(|name| message.get(*name));
        let calls = calls
            .filter(|calls| is_filled(calls))
            .find_map(Value::as_array);
        for call in calls.into_iter().flatten().filter_map(Value::as_object) {
            let function = call.get("function").and_then(Value::as_object);
            let name = function.and_then(|function| first_text(function, &["name"]));
            let (Some(id), Some(name)) = (first_text(call, &["id"]), name) else {
                continue;
            };
            let known = if name == CONFIRM {
                None
            } else {
                let mut call = FunctionCall::new(id.clone(), name.clone(), JsonMap::new());
                match function.and_then(|function| function.get("arguments")) {
                    Some(Value::String(text)) => call.arguments = Some(text.clone().into()),
                    Some(Value::Object(fields)) => call.arguments = Some(fields.clone().into()),
                    _ => {}
                }
                Some((name, canonical(&call.arguments_map())))
            };
            latest.insert(id, known);
        }
    }
    latest
}
