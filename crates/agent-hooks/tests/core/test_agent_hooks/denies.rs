//! A no of a hook at each point.

use agent_framework_agent_hooks::AgentHooks;
use agent_framework_core::AgentExt;
use agent_framework_testkit::{FakeClient, results, say};

use crate::guards::{Records, deny};
use crate::runs::{Weather, agent, asks_weather, hooks, play, weather_agent};

#[tokio::test]
async fn test_input_deny_blocks_run_before_model_call() {
    let (records, client) = (Records::default(), FakeClient::default());
    let hooks = AgentHooks::new().interceptor(deny("input", "injection_blocked"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&client, hooks);
    let end = play(agent.run("evil prompt"), false).await;
    assert_eq!(end.reason(), "injection_blocked");
    assert_eq!(client.calls(), 0);
    assert_eq!(
        records.points(),
        ["agent_startup", "input", "agent_shutdown"]
    );
}

#[tokio::test]
async fn test_pre_model_call_deny_blocks_model_dispatch() {
    let client = FakeClient::default();
    let agent = agent(&client, hooks(deny("pre_model_call", "model_blocked")));
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "model_blocked"
    );
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_post_model_call_deny_discards_response() {
    let client = FakeClient::default();
    let agent = agent(&client, hooks(deny("post_model_call", "response_blocked")));
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "response_blocked"
    );
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_pre_tool_call_deny_blocks_tool_and_continues_loop() {
    let (records, weather) = (Records::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Understood.")]);
    let hooks = AgentHooks::new().interceptor(deny("pre_tool_call", "tool_forbidden"));
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = weather_agent(&client, &weather, hooks);
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), [""; 0]);
    assert!(!records.points().contains(&"post_tool_call"));
    assert_eq!(answer.messages.last().unwrap().text(), "Understood.");
    assert!(results(&answer.messages)[0].1.contains("tool_forbidden"));
}

#[tokio::test]
async fn test_post_tool_call_deny_discards_result() {
    let weather = Weather::new();
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = hooks(deny("post_tool_call", "result_blocked"));
    let agent = weather_agent(&client, &weather, hooks);
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), ["Seattle"]);
    let result = results(&answer.messages)[0].1;
    assert!(!result.contains("weather in Seattle"));
    assert!(result.contains("result_blocked"));
}

#[tokio::test]
async fn test_output_deny_blocks_response() {
    let agent = agent(
        &FakeClient::default(),
        hooks(deny("output", "egress_blocked")),
    );
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "egress_blocked"
    );
}
