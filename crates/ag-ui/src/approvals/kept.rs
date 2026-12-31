//! The decisions that the agent keeps in its session.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// Is there a decision about this call in the approvals of the session?
pub(crate) fn has_answer(record: &JsonMap, occurrence: &str) -> bool {
    record.values().any(|value| is_in(value, occurrence))
}

fn is_in(value: &Value, occurrence: &str) -> bool {
    match value {
        Value::Array(items) => items.iter().any(|item| is_in(item, occurrence)),
        Value::Object(fields) => {
            let kind = fields.get("type");
            let call = fields.get("function_call").and_then(|call| call.get("id"));
            let is_answer = kind.is_some_and(|kind| kind == "function_approval_response");
            is_answer && call.is_some_and(|id| id == occurrence)
                || fields.values().any(|item| is_in(item, occurrence))
        }
        _ => false,
    }
}
