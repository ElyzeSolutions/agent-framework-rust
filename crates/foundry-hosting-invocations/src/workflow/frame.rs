//! One event of a workflow in the form for the caller.

use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_workflows::{DataValue, WorkflowEvent};
use serde_json::{Value, json};

use crate::failure::Failure;

/// The types that can have a secret of the provider.
const ANSWERS: [&str; 4] = [
    "agent_response",
    "agent_response_update",
    "chat_response",
    "chat_response_update",
];
/// With the token somebody could go on with the work at the provider, and the state is only for this host.
const PRIVATE: [&str; 2] = ["continuation_token", "_operation_state"];

/// The frame for an output or for a question. Each other event is not for the caller.
///
/// # Errors
///
/// The value has no JSON form, or it has a link that nobody should open.
pub(super) fn frame(
    event: &WorkflowEvent,
    origins: &ConsentOrigins,
) -> Result<Option<Value>, Failure> {
    Ok(Some(match event {
        WorkflowEvent::Output { executor_id, data } => {
            json!({"type": "output", "data": output(data, origins)?, "executor_id": **executor_id})
        }
        WorkflowEvent::Request(request) => json!({
            "type": "request_info",
            "data": output(&request.data, origins)?,
            "request_id": request.request_id,
            "source_executor_id": request.source_executor_id,
        }),
        _ => return Ok(None),
    }))
}

fn output(data: &DataValue, origins: &ConsentOrigins) -> Result<Value, Failure> {
    let mut value = data.to_json().map_err(|_| {
        // The error can have a part of the value.
        let kind = data.data_type();
        Failure::workflow_output(format!(
            "Workflow output is not JSON-serializable: its type is {kind}."
        ))
    })?;
    // A value can be very deep, so this is no recursion.
    let mut open = vec![&mut value];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(fields) => {
                let kind = fields.get("type").and_then(Value::as_str);
                if kind.is_some_and(|kind| ANSWERS.contains(&kind)) {
                    for name in PRIVATE {
                        fields.remove(name);
                    }
                } else if kind == Some("oauth_consent_request") {
                    let link = fields.get("consent_link").and_then(Value::as_str);
                    if !link.is_some_and(|link| origins.allows(link)) {
                        return Err(Failure::workflow_output(
                            "Workflow output contains an OAuth consent link outside the allowed origins.",
                        ));
                    }
                }
                open.extend(fields.values_mut());
            }
            Value::Array(items) => open.extend(items),
            _ => {}
        }
    }
    Ok(value)
}
