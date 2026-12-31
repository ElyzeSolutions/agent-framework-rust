//! JSON of a workflow, as somebody outside of the program may see it.

use agent_framework_core::types::{Content, ContentKind, JsonMap};
use serde_json::Value;

const APPROVAL: &str = "function_approval_request";

/// The value with each approval request in the form for a person: an argument that the program sets has no value of the model.
pub(super) fn shown(value: Value) -> Value {
    match value {
        Value::Array(items) => items.into_iter().map(shown).collect(),
        Value::Object(fields) => approval(&fields).unwrap_or_else(|| {
            let fields = fields.into_iter();
            Value::Object(fields.map(|(name, value)| (name, shown(value))).collect())
        }),
        other => other,
    }
}

/// `None`: it is no approval request, or the program sets no argument of its call.
fn approval(fields: &JsonMap) -> Option<Value> {
    if fields.get("type").and_then(Value::as_str) != Some(APPROVAL) {
        return None;
    }
    let mut content = Content::from_json(fields.clone()).ok()?;
    content.forced_arguments().next()?;
    let call = content.shown_call()?.into_owned();
    if let ContentKind::ApprovalRequest(request) = &mut content.kind {
        *request.function_call = call;
    }
    serde_json::to_value(content).ok()
}
