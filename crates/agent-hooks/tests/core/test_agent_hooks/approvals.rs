//! A person must decide first, and a hook changes the calls of the model.

use agent_framework_agent::ChatAgent;
use agent_framework_agent_hooks::AgentHooks;
use agent_framework_agent_hooks::sdk::{AgentContext, Interceptor, Verdict};
use agent_framework_core::types::{AgentResponse, Content, FunctionCall};
use agent_framework_core::{AgentExt, ToolCall, ToolError, from_fn};
use agent_framework_testkit::{FakeClient, contents, say, tool};
use serde_json::Value;

use crate::guards::{Allow, Records, guard, transform};
use crate::runs::{Weather, asks_weather, hooks, play, weather_agent};

fn requests(answer: &AgentResponse) -> usize {
    let contents = contents(&answer.messages).into_iter();
    contents.filter_map(Content::as_approval_request).count()
}

/// Asks a person in place of the tool. The tool never ran, so the hooks hear of no result.
async fn asks_a_person(ends_run: bool) {
    let (records, weather) = (Records::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let gate = from_fn(move |call: &mut ToolCall, _| {
        let id = call.context.call_id.clone();
        let asked = FunctionCall::new(id.clone(), call.tool().name(), "{}");
        call.output = Some(vec![Content::approval_request(id, asked)]);
        let end = if ends_run {
            Err(ToolError::EndRun(None))
        } else {
            Ok(())
        };
        Box::pin(std::future::ready(end))
    });
    let agent = weather_agent(&client, &weather, hooks.with_tool(gate));
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), [""; 0]);
    assert!(!records.points().contains(&"post_tool_call"));
    assert_eq!(client.calls(), 1);
    assert_eq!(requests(&answer), 1);
}

#[tokio::test]
async fn test_approval_request_on_normal_return_path_passes_through() {
    asks_a_person(false).await;
}

#[tokio::test]
async fn test_approval_request_on_termination_path_passes_through() {
    asks_a_person(true).await;
}

/// Changes the first call of an answer that has one.
fn change_call(path: &'static str, value: &'static str) -> impl Interceptor + 'static {
    guard("post_model_call", move |event: &AgentContext| {
        let calls = event
            .get("target")
            .and_then(|target| target.get("tool_calls"));
        match calls.and_then(Value::as_array) {
            Some(calls) if !calls.is_empty() => transform(path, value),
            _ => Verdict::allow(),
        }
    })
}

#[tokio::test]
async fn test_tool_call_name_transform_is_applied() {
    let (weather, other) = (
        Weather::new(),
        tool("other_tool", &["location"], |arguments| {
            assert_eq!(arguments["location"], "Seattle");
            "other tool ran".to_owned()
        }),
    );
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let agent = ChatAgent::builder(client).tools(vec![weather.tool.clone(), other.clone()]);
    let hooks = hooks(change_call("$target.tool_calls[0].name", "other_tool"));
    let agent = agent.middleware(hooks).build().unwrap();
    play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), [""; 0]);
    assert_eq!(other.call_count(), 1);
}

#[tokio::test]
async fn test_tool_call_args_transform_must_stay_an_object() {
    let weather = Weather::new();
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = hooks(change_call("$target.tool_calls[0].args", "oops"));
    let agent = weather_agent(&client, &weather, hooks);
    let error = play(agent.run("get the weather"), false).await.error();
    assert!(error.message().contains("args an object"), "{error}");
    assert_eq!(weather.places(), [""; 0]);
}
