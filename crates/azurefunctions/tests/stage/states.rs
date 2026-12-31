//! States of runs that a test prepares.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use agent_framework_durable::backend::{OrchestrationInfo, RunPhase};
use serde_json::{Value, json};

/// The time that each run shows.
pub fn new_year() -> SystemTime {
    UNIX_EPOCH + Duration::from_hours(20_454 * 24)
}

/// An open question as the status of a run has it.
pub fn open(request: &str, executor: &str) -> Value {
    json!({
        "type": "request_info",
        "request_id": request,
        "source_executor_id": executor,
        "data": {"type": "string", "value": "approve?"},
        "response_type": "string",
    })
}

/// The status of a run with this open question.
pub fn waiting(request: &str, executor: &str) -> Value {
    json!({"state": "waiting_for_human_input", "pending_requests": [open(request, executor)]})
}

/// The status of a run that has these runs inside, all from one executor.
pub fn inside_of(executor: &str, runs: &[&str]) -> Value {
    let runs = runs.iter().enumerate();
    let runs = runs.map(|(number, id)| (number.to_string(), json!(id)));
    let runs: serde_json::Map<String, Value> = runs.collect();
    json!({"state": "running", "subworkflows": {executor: runs}})
}

/// The id of an inner run.
pub fn child(parent: &str, executor: &str, number: u64) -> String {
    agent_framework_durable::names::child_instance_id(parent, executor, number).unwrap()
}

/// A prepared state of a run.
pub fn state(id: &str, name: &str, phase: RunPhase) -> OrchestrationInfo {
    let mut state = OrchestrationInfo::new(id, name, phase);
    state.created = Some(new_year());
    state.updated = Some(new_year());
    state
}
