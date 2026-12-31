//! Agents that remember something themselves serve one scope, also behind another agent.

use std::sync::Arc;

use agent_framework_ag_ui::AgUiAgent;
use agent_framework_agent::ProvidedAgent;
use agent_framework_core::types::AgentResponse;
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};

use crate::support::scopes::*;
use crate::support::*;

/// An agent that remembers its caller and cannot say to whom that belongs.
struct Forgetful(AgentInfo);

impl Agent for Forgetful {
    fn info(&self) -> &AgentInfo {
        &self.0
    }

    fn keeps_state(&self) -> bool {
        true
    }

    fn respond(&self, _request: RunRequest) -> AgentStream {
        AgentStream::from_response(AgentResponse::default())
    }
}

fn forgetful() -> Forgetful {
    Forgetful(AgentInfo {
        name: Some("forgetful".into()),
        ..AgentInfo::default()
    })
}

#[tokio::test]
async fn an_agent_that_keeps_something_serves_one_scope() {
    let app = app(AgUiAgent::new(forgetful()), Mode::Authorization);
    no_error(&say_as(&app, "alice", "thread-a", "Hello").await);
    is_conflict(&say_as(&app, "bob", "thread-b", "Hello").await);
    no_error(&say_as(&app, "alice", "thread-c", "Hello").await);
}

/// All callers would share it, and nobody sees which of them the tool works for.
#[test]
fn an_agent_that_keeps_something_is_no_tool_of_a_screen() {
    let tool = tool_of(forgetful(), "forgetful_tool");
    let outer = agent_with("outer", "forgetful_tool", tool);
    let error = try_app(AgUiAgent::new(outer), Mode::SingleUser).unwrap_err();
    assert!(error.to_string().contains("'forgetful_tool'"));
}

#[tokio::test]
async fn a_workflow_behind_context_providers_serves_one_scope() {
    let model = Recorded::new();
    let inner = Arc::new(model.workflow_agent());
    let agent = ProvidedAgent::new(inner, vec![Arc::new(Provider::new("notes"))]).unwrap();
    let app = app(AgUiAgent::new(agent), Mode::Authorization);
    is_completed(&say_as(&app, "alice", "thread-a", "ALICE_ONLY").await);
    is_conflict(&say_as(&app, "bob", "thread-b", "BOB_ONLY").await);
    assert_eq!(model.calls(), 1);
}
