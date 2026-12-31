//! What the agent around another agent gives on.

use std::sync::Mutex;

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, MemorySnapshots, RunContext};
use agent_framework_core::{AgentInfo, AgentStream, OwnState, Tool};
use agent_framework_testkit::tool;

use super::*;
use crate::support::{Stub, kept, play_as, store_with, user_in};

#[test]
fn test_enable_a2ui_returns_runner_wrapping_inner() {
    let inner: Arc<dyn Agent> = Arc::new(Stub::new(&json!([])));
    let runner = A2uiAgent::new(Arc::clone(&inner), a2ui(&designer(&card())));
    assert!(Arc::ptr_eq(runner.agent(), &inner));
}

/// An agent with something to say about its sessions.
struct Special {
    stub: Stub,
    /// The state of the session at the start of each run.
    seen: Arc<Mutex<Vec<Value>>>,
}

impl Agent for Special {
    fn info(&self) -> &AgentInfo {
        self.stub.info()
    }

    fn tools(&self) -> Vec<Tool> {
        vec![tool("search", &[], |_| String::new())]
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        if let Some(session) = &request.session {
            self.seen
                .lock()
                .unwrap()
                .push(session.state().unwrap().into());
            session.set("provider_session", json!("provider-id"));
            session.set("private", json!("preserved"));
        }
        self.stub.respond(request)
    }

    fn session_keys(&self) -> Vec<String> {
        vec!["provider_session".to_owned()]
    }

    fn approval_keys(&self) -> Vec<String> {
        vec!["of_approvals".to_owned()]
    }

    fn provider_keys(&self) -> Vec<String> {
        vec!["of_provider".to_owned()]
    }

    fn history_keys(&self) -> Vec<String> {
        vec!["of_history".to_owned()]
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        self.stub.own_state()
    }
}

fn special() -> (A2uiAgent, Arc<Mutex<Vec<Value>>>) {
    let says = json!([{"contents": [{"type": "text", "text": "ok"}], "role": "assistant"}]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let special = Special {
        stub: Stub::new(&says),
        seen: Arc::clone(&seen),
    };
    (
        A2uiAgent::new(Arc::new(special), a2ui(&designer(&card()))),
        seen,
    )
}

#[test]
fn test_a2ui_agent_delegates_run_loop_attrs_to_inner() {
    let (agent, _) = special();
    let names: Vec<_> = agent
        .tools()
        .iter()
        .map(|tool| tool.name().to_owned())
        .collect();
    assert_eq!(names, ["search", "generate_a2ui"]);
    assert_eq!(agent.session_keys(), ["provider_session"]);
    assert_eq!(agent.approval_keys(), ["of_approvals"]);
    assert_eq!(agent.provider_keys(), ["of_provider"]);
    assert_eq!(agent.history_keys(), ["of_history"]);
    assert!(agent.own_state().is_none());
}

/// The session of the provider is no part of the snapshot, and nobody can bring one in: not the client, and not an old snapshot.
#[tokio::test]
async fn test_a2ui_agent_preserves_provider_state_authority_boundary() {
    let old = json!({"provider_session": "client-or-stale-id", "private": "preserved"});
    let store = store_with(
        "test",
        "thread",
        &json!({"messages": [], "session_state": old}),
    )
    .await;
    let (agent, seen) = special();
    let agent = AgUiAgent::with_options(
        agent,
        AgUiOptions::new().shared_snapshots(Arc::<MemorySnapshots>::clone(&store)),
    );
    let mut input = user_in("thread", "Hello");
    input["state"] = json!({"provider_session": "client-injected"});
    play_as(&agent, &input, RunContext::scoped("test")).await;
    assert_eq!(*seen.lock().unwrap(), [json!({"private": "preserved"})]);
    let kept = kept(&*store, "test", "thread").await;
    assert_eq!(kept["session_state"], json!({"private": "preserved"}));
}
