//! One event of a workflow in the form for the caller.

use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::public_output;
use agent_framework_workflows::{DataValue, WorkflowEvent};
use serde_json::{Value, json};

use crate::failure::Failure;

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
    let value = public_output(data, |link| origins.allows(link));
    value.map_err(|error| Failure::workflow_output(error.message().to_owned()))
}
