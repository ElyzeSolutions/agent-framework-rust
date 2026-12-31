//! Another middleware answers without the model or the tool.

use agent_framework_agent_hooks::AgentHooks;
use agent_framework_core::types::{AgentResponse, Error, ErrorKind, Message};
use agent_framework_core::{
    AgentContext, AgentExt, AgentStream, ChatContext, ChatStream, Halt, IntoToolOutput, Middleware,
    ToolCall, ToolError, from_fn,
};
use agent_framework_testkit::{FakeClient, results, say};
use serde_json::json;

use crate::guards::{Allow, PLAIN_RUN, Records, deny};
use crate::runs::{Weather, agent, asks_weather, hooks, play, weather_agent};

const RUN_WITHOUT_MODEL: [&str; 4] = ["agent_startup", "input", "output", "agent_shutdown"];

/// Answers for the agent.
fn agent_answers(text: Option<&'static str>) -> impl Middleware<AgentContext> {
    from_fn(move |context: &mut AgentContext, _| {
        context.reply = text.map(|text| {
            let answer = AgentResponse::new(vec![Message::assistant(text)]);
            AgentStream::from_response_with(answer, AgentResponse::to_updates)
        });
        Box::pin(std::future::ready(Err(Halt::Stop)))
    })
}

/// Answers for the model.
fn model_answers() -> impl Middleware<ChatContext> {
    from_fn(|context: &mut ChatContext, _| {
        context.reply = Some(ChatStream::from_response(say("cached model reply")));
        Box::pin(std::future::ready(Err(Halt::Stop)))
    })
}

/// Answers for the tool, and ends the run.
fn tool_answers() -> impl Middleware<ToolCall> {
    from_fn(|call: &mut ToolCall, _| {
        call.output = json!({"substituted": "tool result"})
            .into_tool_output()
            .ok();
        Box::pin(std::future::ready(Err(ToolError::EndRun(None))))
    })
}

async fn guarded(is_streamed: bool, text: &'static str) {
    let (records, client) = (Records::default(), FakeClient::default());
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&client, hooks.with_agent(agent_answers(Some(text))));
    let answer = play(agent.run("hello"), is_streamed).await;
    assert_eq!(answer.answer(is_streamed).text(), text);
    assert_eq!(client.calls(), 0);
    assert_eq!(records.points(), RUN_WITHOUT_MODEL);
}

async fn denied(is_streamed: bool) {
    let hooks = hooks(deny("output", "egress_blocked"));
    let hooks = hooks.with_agent(agent_answers(Some("cached payload")));
    let agent = agent(&FakeClient::default(), hooks);
    let end = play(agent.run("hello"), is_streamed).await;
    assert_eq!(end.reason(), "egress_blocked");
}

#[tokio::test]
async fn test_agent_seam_short_circuit_result_is_guarded() {
    guarded(false, "cached payload").await;
}

#[tokio::test]
async fn test_agent_seam_short_circuit_result_can_be_denied() {
    denied(false).await;
}

#[tokio::test]
async fn test_streaming_short_circuit_stream_is_guarded() {
    guarded(true, "cached stream").await;
}

#[tokio::test]
async fn test_streaming_short_circuit_deny_releases_nothing() {
    denied(true).await;
}

#[tokio::test]
async fn test_chat_seam_short_circuit_result_is_guarded() {
    let (records, client) = (Records::default(), FakeClient::default());
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(&client, hooks.with_chat(model_answers()));
    let answer = play(agent.run("hello"), false).await.end.unwrap();
    assert_eq!(answer.text(), "cached model reply");
    assert_eq!(client.calls(), 0);
    assert_eq!(records.points(), PLAIN_RUN);
}

#[tokio::test]
async fn test_chat_seam_short_circuit_result_can_be_denied() {
    let client = FakeClient::default();
    let hooks = hooks(deny("post_model_call", "response_blocked"));
    let agent = agent(&client, hooks.with_chat(model_answers()));
    assert_eq!(
        play(agent.run("hello"), false).await.reason(),
        "response_blocked"
    );
    assert_eq!(client.calls(), 0);
}

#[tokio::test]
async fn test_streaming_short_circuit_without_result_closes_trail() {
    let records = Records::default();
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let agent = agent(
        &FakeClient::default(),
        hooks.with_agent(agent_answers(None)),
    );
    let end = play(agent.run("hello"), true).await;
    assert_eq!(end.updates, []);
    assert_eq!(end.end.unwrap().messages, []);
    assert_eq!(
        records.points(),
        ["agent_startup", "input", "agent_shutdown"]
    );
}

/// Python has the object itself here. In this version the result of a tool is always what the model reads, and that is its JSON.
#[tokio::test]
async fn test_function_seam_foreign_termination_is_bracketed() {
    let (guard, weather) = (Allow::default(), Weather::new());
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = hooks(guard.clone()).with_tool(tool_answers());
    let agent = weather_agent(&client, &weather, hooks);
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    assert_eq!(weather.places(), [""; 0]);
    let event = guard.at("post_tool_call").remove(0);
    let value = event["tool_result"]["value"].as_str().unwrap();
    let value: serde_json::Value = serde_json::from_str(value).unwrap();
    assert_eq!(value, json!({"substituted": "tool result"}));
    assert!(results(&answer.messages)[0].1.contains("substituted"));
}

#[tokio::test]
async fn test_function_seam_foreign_termination_result_can_be_denied() {
    let client = FakeClient::new([asks_weather("Seattle"), say("Final response")]);
    let hooks = hooks(deny("post_tool_call", "result_blocked")).with_tool(tool_answers());
    let agent = weather_agent(&client, &Weather::new(), hooks);
    let answer = play(agent.run("get the weather"), false).await.end.unwrap();
    let result = results(&answer.messages)[0].1;
    assert!(!result.contains("substituted"));
    assert!(result.contains("result_blocked"));
}

#[tokio::test]
async fn test_streaming_setup_failure_still_closes_trail() {
    let records = Records::default();
    let hooks = AgentHooks::new().interceptor(Allow::default());
    let hooks = hooks.record_sink(records.sink()).middleware().unwrap();
    let boom = from_fn(|_: &mut AgentContext, _| {
        let error = Error::new(ErrorKind::InvalidValue, "boom");
        Box::pin(std::future::ready(Err(error.into())))
    });
    let agent = agent(&FakeClient::default(), hooks.with_agent(boom));
    let error = play(agent.run("hello"), true).await.error();
    assert_eq!(error.message(), "boom");
    assert_eq!(
        records.points(),
        ["agent_startup", "input", "agent_shutdown"]
    );
}
