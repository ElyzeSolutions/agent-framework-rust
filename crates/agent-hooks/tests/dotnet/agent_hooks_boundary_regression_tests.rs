//! `AgentHooksBoundaryRegressionTests.cs`: the places where something could go around the hooks.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::sdk::{AgentContext, Interceptor, Verdict};
use agent_framework_core::types::{AgentResponse, ContinuationToken, JsonMap, Message, Result};
use agent_framework_core::{
    AgentExt, BoxFuture, ContextProvider, MiddlewareSet, Session, Tool, ToolCall, Turn, from_fn,
};
use agent_framework_testkit::{FakeClient, say};
use serde_json::{Value, json};

use crate::guards::{Allow, deny, guard};
use crate::runs::{Weather, agent, asks_weather, hooks, play};

const MARKER: &str = "SECRET-TOKEN-42";

/// The history of an agent that names none waits for the hooks too.
#[tokio::test]
async fn default_provider_denied_output_never_becomes_durable_async() {
    for is_streamed in [false, true] {
        let session = Session::new();
        let client = FakeClient::new([say(MARKER), say("second turn ok")]);
        let guard = guard("output", |event: &AgentContext| {
            if event["target"].to_string().contains(MARKER) {
                return Verdict::deny(Some("secret".to_owned()), None);
            }
            Verdict::allow()
        });
        let agent = agent(&client, hooks(guard));
        let run = agent.run("hi").session(&session);
        assert_eq!(play(run, is_streamed).await.reason(), "secret");
        let state = Value::Object(session.state().unwrap()).to_string();
        assert!(!state.contains(MARKER), "{state}");

        let run = agent.run("next question").session(&session);
        play(run, is_streamed).await.end.unwrap();
        let requests = client.requests();
        let mut texts = requests[1].messages.visible().map(Message::text);
        assert!(texts.all(|text| !text.contains(MARKER)));
    }
}

#[tokio::test]
async fn default_provider_permitted_output_still_persists_async() {
    let session = Session::new();
    let client = FakeClient::new([say("first answer"), say("second answer")]);
    let agent = agent(&client, hooks(Allow::default()));
    for question in ["first question", "second question"] {
        let run = agent.run(question).session(&session);
        play(run, false).await.end.unwrap();
    }
    let requests = client.requests();
    let texts: Vec<_> = requests[1].messages.visible().map(Message::text).collect();
    assert_eq!(texts, ["first question", "first answer", "second question"]);
}

/// Other tool middleware of the program works together with the hooks.
#[tokio::test]
async fn outer_function_middleware_composition_is_supported_async() {
    let (guard, weather) = (Allow::default(), Weather::new());
    let calls = Arc::<AtomicUsize>::default();
    let count = Arc::clone(&calls);
    let counts = from_fn(move |call: &mut ToolCall, next| {
        count.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move { next.run(call).await })
    });
    let mut set = MiddlewareSet::new().with_tool(counts);
    set.extend(hooks(guard.clone()));
    let client = FakeClient::new([asks_weather("Paris"), say("done")]);
    let agent = ChatAgent::builder(client).tools(weather.tool.clone());
    let agent = agent.middleware(set).build().unwrap();
    let answer = play(agent.run("weather?"), false).await.end.unwrap();
    assert_eq!(answer.messages.last().unwrap().text(), "done");
    assert_eq!(calls.load(Ordering::Relaxed), 1);
    assert_eq!(guard.at("pre_tool_call").len(), 1);
    assert_eq!(guard.at("post_tool_call").len(), 1);
}

/// The updates of a run with hooks are made from the answer. They still say how to go on with work at the service.
#[test]
fn rederived_updates_preserve_the_continuation_token() {
    let token = ContinuationToken(JsonMap::from_iter([("id".to_owned(), json!("t1"))]));
    for messages in [vec![Message::assistant("[final]")], Vec::new()] {
        let answer = AgentResponse {
            messages,
            continuation_token: Some(token.clone()),
            ..AgentResponse::default()
        };
        let updates = answer.to_updates();
        assert_eq!(
            updates.last().unwrap().continuation_token,
            Some(token.clone())
        );
    }
}

/// Gives the run a tool that the agent does not have.
struct Adds(Tool);

impl ContextProvider for Adds {
    fn id(&self) -> &'static str {
        "adds"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        turn.add_tool(self.0.clone());
        Box::pin(async { Ok(()) })
    }
}

/// A run whose only tool comes from a provider: the last text, and the places that the tool was asked for.
async fn with_tool_of_a_provider(guard: impl Interceptor + 'static) -> (String, Vec<String>) {
    let weather = Weather::new();
    let client = FakeClient::new([asks_weather("Paris"), say("done")]);
    let agent = ChatAgent::builder(client).provider(Adds(weather.tool.clone()));
    let agent = agent.middleware(hooks(guard)).build().unwrap();
    let answer = play(agent.run("weather?"), false).await.end.unwrap();
    (answer.messages.last().unwrap().text(), weather.places())
}

#[tokio::test]
async fn context_provider_added_tools_are_bracketed_by_the_tool_seam_async() {
    let guard = Allow::default();
    let (text, places) = with_tool_of_a_provider(guard.clone()).await;
    assert_eq!((text.as_str(), places), ("done", vec!["Paris".to_owned()]));
    let start = &guard.at("agent_startup")[0]["agent_init"];
    assert_eq!(start["tools_registered"], json!([]));
    let request = &guard.at("pre_model_call")[0];
    assert_eq!(request["tools"][0]["name"], "weather_tool");
    assert_eq!(guard.at("pre_tool_call").len(), 1);
    assert_eq!(guard.at("post_tool_call").len(), 1);
}

#[tokio::test]
async fn context_provider_added_tool_deny_blocks_invocation_async() {
    let (text, places) = with_tool_of_a_provider(deny("pre_tool_call", "tool_blocked")).await;
    assert_eq!((text.as_str(), places), ("done", Vec::new()));
}
