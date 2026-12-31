//! `AgentHooksEnforcementTests.cs`: what a run does with the answers of the hooks.

use agent_framework_core::AgentExt;
use agent_framework_core::types::ChatResponse;
use agent_framework_testkit::FakeClient;
use serde_json::json;

use agent_framework_agent_hooks::AgentHooks;

use crate::guards::{Allow, change, deny};
use crate::runs::{Weather, agent, asks_weather, hooks, play, weather_agent};

#[tokio::test]
async fn tool_calls_ride_tool_calls_projection_async() {
    let guard = Allow::default();
    let client = FakeClient::new([asks_weather("Paris"), ChatResponse::default()]);
    let agent = weather_agent(&client, &Weather::new(), hooks(guard.clone()));
    play(agent.run("weather?"), false).await.end.unwrap();
    let event = guard.at("post_model_call").remove(0);
    let call = json!({"id": "call_1", "name": "weather_tool", "args": {"location": "Paris"}});
    assert_eq!(event["target"]["tool_calls"], json!([call]));
    assert_eq!(event["target"]["content"], json!(null));
}

#[tokio::test]
async fn post_model_call_transform_writes_back_into_response_async() {
    for is_streamed in [false, true] {
        let guard = change("post_model_call", "$target.content", "[model answer]");
        let agent = agent(&FakeClient::default(), hooks(guard));
        let answer = play(agent.run("hi"), is_streamed).await.answer(is_streamed);
        assert_eq!(answer.text(), "[model answer]");
    }
}

#[tokio::test]
async fn denied_run_still_closes_session_trail_async() {
    for point in ["input", "pre_model_call", "post_model_call", "output"] {
        let guard = Allow::default();
        let set = AgentHooks::new().interceptor(guard.clone());
        let set = set.interceptor(deny(point, "no")).middleware().unwrap();
        let agent = agent(&FakeClient::default(), set);
        assert_eq!(play(agent.run("hi"), false).await.reason(), "no");
        let ends = guard.at("agent_shutdown");
        assert_eq!(ends.len(), 1);
        assert_eq!(ends[0]["summary"]["reason"], "error");
    }
}
