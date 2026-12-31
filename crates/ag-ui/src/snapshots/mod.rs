//! Stored conversations.

mod overlap;
mod results;

use agent_framework_core::types::JsonMap;
use serde_json::Value;

use crate::json::{first_text, is_filled};

pub use overlap::extend_history;
pub use results::place_results;

/// The id of the call that a message of a tool answers.
fn call_id_of(message: &JsonMap) -> Option<String> {
    first_text(
        message,
        &["toolCallId", "tool_call_id", "actionExecutionId"],
    )
}

/// The ids of the calls in a message.
fn calls_of(message: &JsonMap) -> impl Iterator<Item = String> {
    let calls = ["tool_calls", "toolCalls"]
        .iter()
        .filter_map(|name| message.get(*name))
        .find(|calls| is_filled(calls))
        .and_then(Value::as_array);
    let calls = calls.into_iter().flatten().filter_map(Value::as_object);
    calls.filter_map(|call| first_text(call, &["id"]))
}
