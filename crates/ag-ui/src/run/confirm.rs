//! The answer of a person to a change of the state. It needs no model.

use std::fmt::Write as _;

use agent_framework_core::types::{JsonMap, Message};
use serde_json::Value;

/// The answer in the last message: an object with `accepted` and `steps`, from the question `confirm_changes`.
pub(super) fn confirmed(messages: &[Message]) -> Option<JsonMap> {
    let last = messages.last()?;
    if last.additional_properties.get("is_tool_result") != Some(&Value::Bool(true)) {
        return None;
    }
    let texts = last.contents.iter().filter_map(|content| content.as_text());
    texts
        .filter_map(|text| serde_json::from_str::<JsonMap>(text).ok())
        .find(|answer| answer.contains_key("accepted") && answer.contains_key("steps"))
}

/// What the agent says to this answer.
pub(super) fn reply(answer: &JsonMap) -> String {
    if answer.get("accepted") != Some(&Value::Bool(true)) {
        return "No problem! What would you like me to change about the plan?".to_owned();
    }
    let steps = answer.get("steps").and_then(Value::as_array);
    let steps = steps.into_iter().flatten().filter_map(Value::as_object);
    let enabled: Vec<_> = steps
        .filter(|step| step.get("status").is_some_and(|status| status == "enabled"))
        .collect();
    if enabled.is_empty() {
        return "Changes confirmed and applied successfully!".to_owned();
    }
    let mut text = format!("Executing {} approved steps:\n\n", enabled.len());
    for (position, step) in enabled.iter().enumerate() {
        let about = step
            .get("description")
            .map_or_else(|| "Step".to_owned(), crate::json::text_of);
        let _ = writeln!(text, "{}. {about}", position + 1);
    }
    text.push_str("\nAll steps completed successfully!");
    text
}

/// The id of the question that the last message answers.
pub(super) fn question(messages: &[Message]) -> Option<String> {
    let properties = &messages.last()?.additional_properties;
    crate::json::first_text(properties, &["tool_call_id"])
}
