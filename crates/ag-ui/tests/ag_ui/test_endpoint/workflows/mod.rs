//! The address of a workflow.

mod approvals;
mod as_agent;
mod basics;
mod checkpoints;
mod factory;
mod owners;
mod requests;
mod snapshots;

use agent_framework_ag_ui::{AgUiWorkflow, Endpoint, EventSource, RequestFacts};

use crate::support::*;

/// The person says where to fly. `United` or `KLM`.
fn choose(airline: &str) -> Value {
    answer("flight-choice", &json!({"airline": airline}))
}

/// The scope of a request is `forwardedProps.tenant`. No real program can do that.
fn by_tenant(source: impl EventSource + 'static) -> Endpoint {
    let builder = Endpoint::builder(source).scope(|caller| async move {
        let fields = caller.input.forwarded_props.clone().unwrap();
        Ok(RequestFacts::scoped(fields["tenant"].as_str().unwrap()))
    });
    builder.build().unwrap()
}

fn is_not_found(events: &Value) {
    assert_eq!(codes(events), json!(["WORKFLOW_RESUME_NOT_FOUND"]));
    assert!(!types(events).contains(&"TEXT_MESSAGE_CONTENT".to_owned()));
    assert!(!types(events).contains(&"TOOL_CALL_START".to_owned()));
}

fn has_booked(events: &Value, airline: &str) {
    no_error(events);
    let text = workflow::texts(events);
    assert_eq!(text, format!("Booked {airline}"));
}

/// An endpoint of the flight workflow without anything else.
fn flight_app() -> Endpoint {
    endpoint(AgUiWorkflow::new(workflow::flights()))
}

/// `_reported_thread_ids(events)`: the one id that all events have.
fn reported(events: &Value) -> Value {
    let ids = items(events).filter_map(|event| event.get("threadId"));
    let ids: std::collections::BTreeSet<_> = ids.map(text).collect();
    assert_eq!(ids.len(), 1);
    ids.first().unwrap().as_str().into()
}
