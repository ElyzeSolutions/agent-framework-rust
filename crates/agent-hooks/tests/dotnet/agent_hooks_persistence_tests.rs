//! `AgentHooksPersistenceTests.cs`: what the histories and the other providers get.

use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::Interceptor;
use agent_framework_core::types::Result;
use agent_framework_core::{AgentExt, BoxFuture, ContextProvider, FinishedTurn, Session};
use agent_framework_testkit::{FakeClient, say};
use serde_json::Value;

use crate::guards::{Allow, change, deny};
use crate::runs::{Weather, asks_weather, hooks, play, stored};

/// Remembers the answers of the runs that ended well.
#[derive(Clone, Default)]
struct Learns(Arc<Mutex<Vec<String>>>);

impl ContextProvider for Learns {
    fn id(&self) -> &'static str {
        "learns"
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().push(turn.answer.text());
        Box::pin(async { Ok(()) })
    }
}

/// What a provider learns from a run with this hook.
async fn learned(guard: impl Interceptor + 'static, is_streamed: bool) -> Vec<String> {
    let provider = Learns::default();
    let agent = ChatAgent::builder(FakeClient::new([say("raw")])).provider(provider.clone());
    let agent = agent.middleware(hooks(guard)).build().unwrap();
    let _ = play(agent.run("hi"), is_streamed).await;
    provider.0.lock().unwrap().clone()
}

#[tokio::test]
async fn denied_output_never_reaches_context_providers_async() {
    for is_streamed in [false, true] {
        assert_eq!(learned(deny("output", "no"), is_streamed).await, [""; 0]);
    }
}

#[tokio::test]
async fn permitted_run_reaches_context_providers_post_verdict_async() {
    for is_streamed in [false, true] {
        let guard = change("output", "$target.content", "[final]");
        assert_eq!(learned(guard, is_streamed).await, ["[final]"]);
    }
}

#[tokio::test]
async fn permitted_run_persists_exactly_once_async() {
    let session = Session::new();
    let agent = ChatAgent::builder(FakeClient::new([say("fine")]));
    let agent = agent.middleware(hooks(Allow::default())).build().unwrap();
    let run = agent.run("hi").session(&session);
    play(run, false).await.end.unwrap();
    assert_eq!(stored(&session, "in_memory"), ["hi", "fine"]);
}

/// The model asked for a tool, and the hooks allowed it. That happened, also when the last answer does not go out.
#[tokio::test]
async fn per_service_call_persistence_is_covered_by_its_own_verdict_async() {
    let (session, weather) = (Session::new(), Weather::new());
    let client = FakeClient::new([asks_weather("Paris"), say("done")]);
    let agent = ChatAgent::builder(client).tools(weather.tool.clone());
    let agent = agent.save_each_call(true);
    let agent = agent.middleware(hooks(deny("output", "egress_blocked")));
    let agent = agent.build().unwrap();
    let run = agent.run("weather?").session(&session);
    assert_eq!(play(run, false).await.reason(), "egress_blocked");
    let state = Value::Object(session.state().unwrap());
    let saved = state["in_memory"]["messages"].to_string();
    // `post_model_call` decides about the calls with tools, and `output` about the last text.
    assert!(saved.contains("function_call"), "{saved}");
    assert!(!saved.contains("done"), "{saved}");
}
