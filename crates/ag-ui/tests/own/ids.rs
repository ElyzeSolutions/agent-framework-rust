//! Ids that other programs read too.

use std::sync::{Arc, Mutex};

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, RunContext, session_id};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, ContextProvider, Turn, keys};
use agent_framework_testkit::{FakeClient, in_time, say};
use futures_util::StreamExt as _;
use serde_json::json;

/// A server that changes from Python to Rust must find its sessions again.
#[test]
fn the_id_of_a_session_is_the_one_of_python() {
    let scoped = session_id(Some("tenant-ä"), "t\u{7f}😀");
    assert!(
        scoped.ends_with("5e9590303c8dda4ff10ba50b5c69dc33caafc0b234aca341002042fab2ddba5d"),
        "{scoped}"
    );
    let scoped = session_id(None, "ag-ui:v1:x");
    assert!(
        scoped.ends_with("dfe2e2de804ec0695ac7d10c575faac7365af59279e2599368de74c3f2cdc135"),
        "{scoped}"
    );
}

/// Writes down the state of the session.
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

/// An agent below this one can trust the id, and this one does not say so. The screen must not choose it.
#[tokio::test]
async fn the_id_of_the_user_never_comes_from_a_screen() {
    let look = Look::default();
    let agent = ChatAgent::builder(FakeClient::new([say("Hi")])).provider(look.clone());
    let agent = AgUiAgent::with_options(agent.build().unwrap(), AgUiOptions::new());
    let input = json!({
        "thread_id": "t",
        "messages": [{"role": "user", "content": "Hello"}],
        "state": {"color": "red", keys::USER_IDENTITY: "mallory"},
    });
    let mut events = agent.run(serde_json::from_value(input).unwrap(), RunContext::new());
    in_time(async { while events.next().await.is_some() {} }).await;
    let seen = look.0.lock().unwrap();
    assert_eq!(seen[0]["color"], "red");
    assert_eq!(seen[0].get(keys::USER_IDENTITY), None);
}
