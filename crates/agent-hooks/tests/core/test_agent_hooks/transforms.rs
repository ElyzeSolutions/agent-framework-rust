//! A hook changes a value.

use agent_framework_agent_hooks::AgentHooks;
use agent_framework_core::AgentExt;
use agent_framework_testkit::{FakeClient, results, say};
use serde_json::json;

use crate::guards::{Allow, change};
use crate::runs::{Weather, agent, asks_weather, hooks, play, weather_agent};

/// Python also changes the message of the caller. Here the run has its own copy, so the caller keeps what it wrote.
#[tokio::test]
async fn test_input_transform_writes_back_into_run_messages() {
    let client = FakeClient::default();
    let agent = agent(
        &client,
        hooks(change("input", "$target.content", "[redacted]")),
    );
    let answer = play(agent.run("my SSN is 123-45-6789"), false).await;
    assert_eq!(answer.end.unwrap().text(), "test response - [redacted]");
}

#[tokio::test]
async fn test_pre_model_call_transform_writes_back_into_request() {
    let hooks = hooks(change("pre_model_call", "$target[0].content", "[masked]"));
    let agent = agent(&FakeClient::default(), hooks);
    let answer = play(agent.run("raw PII 123-45-6789"), false).await;
    assert_eq!(answer.end.unwrap().text(), "test response - [masked]");
}

#[tokio::test]
async fn test_pre_tool_call_transform_writes_back_into_arguments() {
    let (guard, weather) = (Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks =
        AgentHooks::new().interceptor(change("pre_tool_call", "$target.location", "Redmond"));
    let hooks = hooks.interceptor(guard.clone()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), ["Redmond"]);
    let event = guard.at("post_tool_call").remove(0);
    assert_eq!(event["tool_call"]["args"], json!({"location": "Redmond"}));
    assert_eq!(event["tool_result"]["value"], "weather in Redmond");
}

#[tokio::test]
async fn test_post_tool_call_transform_writes_back_into_result() {
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = hooks(change("post_tool_call", "$target", "[scrubbed]"));
    let agent = weather_agent(&client, &Weather::new(), hooks);
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(results(&answer.messages), [("call_1", "[scrubbed]")]);
}

#[tokio::test]
async fn test_output_transform_writes_back_into_response() {
    let hooks = hooks(change("output", "$target.content", "[card:redacted]"));
    let agent = agent(&FakeClient::default(), hooks);
    let answer = play(agent.run("what is my card number?"), false).await;
    assert_eq!(answer.end.unwrap().text(), "[card:redacted]");
}
