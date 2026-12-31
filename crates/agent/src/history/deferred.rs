//! Leaves out results that a workflow keeps while a call for a computer waits.

use std::collections::HashMap;

use agent_framework_core::types::{Content, ContentKind, Message};

/// Removes the results of local calls that stand next to an open call for a computer.
///
/// The workflow gives these results to the agent again, together with the answer of the computer. A history that has them too would
/// show them to the model two times. A result without its call stays.
pub(crate) fn without_deferred_results(messages: &[Message]) -> Vec<Message> {
    let start = messages
        .iter()
        .position(|message| message.contents.iter().any(waits_for_computer));
    let (before, turn) = messages.split_at(start.unwrap_or(messages.len()));
    let mut calls: HashMap<&str, usize> = HashMap::new();
    for call_id in turn.iter().flat_map(|one| &one.contents).filter_map(call) {
        *calls.entry(call_id).or_default() += 1;
    }
    let mut kept = before.to_vec();
    for message in turn {
        let mut message = message.clone();
        let had = message.contents.len();
        message.contents.retain(|content| {
            let result = content.as_function_result();
            let open = result.and_then(|result| calls.get_mut(result.call_id.as_str()));
            match open {
                Some(open) if *open > 0 => {
                    *open -= 1;
                    false
                }
                _ => true,
            }
        });
        if had == 0 || !message.contents.is_empty() {
            kept.push(message);
        }
    }
    kept
}

fn waits_for_computer(content: &Content) -> bool {
    content.user_input_request && content.as_computer_call().is_some()
}

/// The `call_id` of a call that the framework runs itself.
fn call(content: &Content) -> Option<&str> {
    let ContentKind::FunctionCall(call) = &content.kind else {
        return None;
    };
    let has_id = call.id.as_ref().is_some_and(|id| !id.is_empty());
    let is_ours = has_id && !call.informational_only && !call.call_id.is_empty();
    is_ours.then_some(call.call_id.as_str())
}
