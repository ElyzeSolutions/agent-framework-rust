//! An agent that is a tool of another agent.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{FunctionCall, Result};
use agent_framework_core::{AgentExt, BoxFuture, ContextProvider, Session, Turn, keys};
use agent_framework_testkit::{FakeClient, answer, in_time, say};

/// Writes down the keys of the session.
#[derive(Clone, Default)]
struct Keys(Arc<Mutex<Vec<String>>>);

impl ContextProvider for Keys {
    fn id(&self) -> &'static str {
        "keys"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let state = turn.session.state()?;
            self.0.lock().unwrap().extend(state.keys().cloned());
            Ok(())
        })
    }
}

/// The outer run writes down its open calls and the late messages that it took. They are its own business.
#[tokio::test]
async fn a_shared_session_shows_nothing_of_the_work_of_the_outer_run() {
    let seen = Keys::default();
    let child = ChatAgent::builder(FakeClient::new([say("inner")])).provider(seen.clone());
    let tool = child.build().unwrap().as_tool().name("delegate");
    let tool = tool.shares_session().build().unwrap();
    let call = FunctionCall::new("c1", "delegate", r#"{"task": "work"}"#).into();
    let client = FakeClient::new([answer(vec![call]), say("outer")]);
    let agent = ChatAgent::builder(client).tools(tool).build().unwrap();
    let session = Session::new();
    session.set("shared", 1);
    agent_framework_engine::enqueue_messages(&session, ["late"]).unwrap();
    let answer = in_time(agent.run("go").session(&session)).await.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "outer");
    let mut seen = seen.0.lock().unwrap().clone();
    // The inner run has open calls of its own.
    seen.retain(|key| key != keys::OPEN_BATCH);
    assert_eq!(seen, ["shared"]);
}
