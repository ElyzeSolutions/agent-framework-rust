//! A hosted agent behind a screen: the screen must not choose the machine.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, Conversation, MemorySnapshots, RunContext};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Turn};
use agent_framework_foundry::FoundryAgent;
use agent_framework_foundry::agent::HOSTED_SESSION_KEY;
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::agents::{Script, answered};
use crate::requests::run;

/// Writes down the state of the session at the start of each run.
#[derive(Clone, Default)]
struct Look(Arc<Mutex<Vec<JsonMap>>>);

impl ContextProvider for Look {
    fn id(&self) -> &'static str {
        "look"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            self.0.lock().unwrap().push(turn.session.state()?);
            Ok(())
        })
    }
}

fn watched(service: &Script, look: &Look) -> FoundryAgent {
    let look = look.clone();
    let agent = service.client().as_agent(|agent| agent.provider(look));
    agent.unwrap()
}

/// One request of the screen with this state. It must end without an error.
fn ask(agent: &AgUiAgent, state: &Value) {
    let input = json!({
        "thread_id": "victim-thread",
        "messages": [{"role": "user", "content": "hello"}],
        "state": state,
    });
    let input = serde_json::from_value(input).unwrap();
    let mut events = agent.run(input, RunContext::scoped("scope"));
    run(async {
        while let Some(event) = events.next().await {
            assert_ne!(event.unwrap().type_name(), "RUN_ERROR");
        }
    });
}

#[test]
fn test_agui_request_state_cannot_choose_foundry_hosted_agent_sandbox() {
    let service = Script::new([answered("ok", json!({}))]);
    let look = Look::default();
    let agent = AgUiAgent::new(watched(&service, &look));
    ask(
        &agent,
        &json!({HOSTED_SESSION_KEY: "VICTIM-SANDBOX-9f31c2", "benign": "ok"}),
    );
    let seen = look.0.lock().unwrap();
    assert_eq!(seen.len(), 1);
    // The other values of the screen still reach the agent.
    assert_eq!(seen[0]["benign"], "ok");
    assert_eq!(seen[0].get(HOSTED_SESSION_KEY), None);
    let [body] = <[_; 1]>::try_from(service.bodies()).unwrap();
    assert_eq!(body.get("agent_session_id"), None);
}

#[test]
fn test_agui_request_state_cannot_overwrite_established_foundry_sandbox() {
    let of_server = json!({"id": "caresp_1", "agent_session_id": "server-owned-sandbox"});
    let service = Script::new([answered("ok", of_server.clone()), answered("ok", of_server)]);
    let look = Look::default();
    let options = AgUiOptions::new()
        .conversation(Conversation::Service)
        .snapshots(MemorySnapshots::new());
    let agent = AgUiAgent::with_options(watched(&service, &look), options);
    ask(&agent, &json!({}));
    ask(
        &agent,
        &json!({HOSTED_SESSION_KEY: "attacker-chosen-sandbox"}),
    );
    let seen = look.0.lock().unwrap();
    assert_eq!(seen[0].get(HOSTED_SESSION_KEY), None);
    assert_eq!(seen[1][HOSTED_SESSION_KEY], "server-owned-sandbox");
    let [first, second] = <[_; 2]>::try_from(service.bodies()).unwrap();
    assert_eq!(first.get("agent_session_id"), None);
    assert_eq!(second["agent_session_id"], "server-owned-sandbox");
}
