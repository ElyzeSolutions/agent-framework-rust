//! An agent with a workflow as a tool is refused, and not served.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_ag_ui::{AgUiAgent, AgUiWorkflow};

use crate::support::no_error;
use crate::support::scopes::*;
use crate::support::workflow::texts;
use crate::test_workflow_agent_tool_detection::Growing;

const REJECTED: &str = "WORKFLOW_AGENT_TOOL_UNSUPPORTED";

#[test]
fn test_endpoint_rejects_a_runner_that_exposes_a_workflow_agent_as_a_tool() {
    for (form, endpoint) in forms() {
        let error = endpoint.expect_err(form).to_string();
        assert!(error.contains("WorkflowAgent::as_tool()"), "{form}");
        assert!(error.contains(WORKFLOW_TOOL), "{form}");
    }
}

#[test]
fn test_endpoint_registers_a_workflow_factory_without_calling_it() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let source = AgUiWorkflow::per_thread(move |_| {
        counter.fetch_add(1, Ordering::SeqCst);
        Ok(holder(Recorded::new().workflow_tool()))
    });
    app(source, Mode::SingleUser);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn test_workflow_factory_that_builds_a_workflow_agent_tool_ends_the_run() {
    for mode in MODES {
        let model = Recorded::new();
        let inner = model.clone();
        let source = AgUiWorkflow::per_thread(move |_| Ok(holder(inner.workflow_tool())));
        let events = say_as(&app(source, mode), "alice", "thread-a", "ALICE_ONLY").await;
        is_refused(&events, REJECTED);
        assert_eq!(model.calls(), 0);
    }
}

#[tokio::test]
async fn test_agent_that_gains_a_workflow_agent_tool_after_registration_ends_the_run() {
    for mode in MODES {
        let model = Recorded::new();
        let agent = Growing::new("outer");
        let app = app(AgUiAgent::new(agent.clone()), mode);
        agent.gets(model.workflow_tool());
        let events = say_as(&app, "alice", "thread-a", "ALICE_ONLY").await;
        is_refused(&events, REJECTED);
        assert_eq!(model.calls(), 0);
    }
}

#[tokio::test]
async fn test_endpoint_still_serves_an_agent_that_exposes_an_ordinary_agent_as_a_tool() {
    for mode in MODES {
        let model = Recorded::new();
        let inner = tool_of(model.agent(), "sub_agent_tool");
        let outer = agent_with("outer", "sub_agent_tool", inner);
        let app = app(AgUiAgent::new(outer), mode);
        for (person, thread, text) in [
            ("alice", "thread-a", "ALICE_ONLY"),
            ("bob", "thread-b", "BOB_ONLY"),
        ] {
            let events = say_as(&app, person, thread, text).await;
            no_error(&events);
            assert!(texts(&events).contains(OUTER_REPLY));
        }
        // The agent inside starts each time from a new session.
        assert_eq!(model.calls(), 2);
        assert!(!model.saw("ALICE_ONLY", 1));
    }
}
