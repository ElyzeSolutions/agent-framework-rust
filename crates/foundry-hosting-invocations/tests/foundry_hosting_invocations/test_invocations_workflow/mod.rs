//! The host for workflows.

mod frames;
mod test_native_workflow_agent_executors;
mod test_native_workflow_concurrency;
mod test_native_workflow_configuration;
mod test_native_workflow_pending_replies;
mod test_native_workflow_streaming_lifecycle;
mod test_native_workflow_turns;
mod test_stored_output_limit;
mod test_workflow_date_output;
mod test_workflow_frame_buffer;
mod test_workflow_output;

use agent_framework_core::types::Message;
use agent_framework_foundry_hosting::WorkflowTurn;
use agent_framework_foundry_hosting_invocations::InvocationsWorkflowHost;
use agent_framework_workflows::{DataValue, Workflow};
use serde_json::{Value, json};

use crate::support::Caller;
use crate::support::flows::{host, scripted, text_turn};
use crate::support::states::States;

fn call(caller: &Caller, id: &str) -> Caller {
    caller.with_header("x-agent-foundry-call-id", id)
}

fn ticket(id: &str, is_stream: bool) -> Value {
    json!({"ticket_id": id, "stream": is_stream})
}

fn text(is_stream: bool) -> Value {
    json!({"text": "go", "stream": is_stream})
}

/// A host whose workflow gives these values.
fn giving(values: Vec<DataValue>) -> InvocationsWorkflowHost {
    let make = move || scripted(values.clone(), None);
    host(&States::default(), make, text_turn)
}

/// A host for a workflow whose first executor is an agent.
fn with_agent(
    states: &States,
    make: impl Fn() -> Workflow + Send + Sync + 'static,
) -> InvocationsWorkflowHost {
    host(states, make, |body| {
        let turn = WorkflowTurn::input(vec![Message::user("hello")]);
        Ok(turn.with_stream(body["stream"] == true))
    })
}
