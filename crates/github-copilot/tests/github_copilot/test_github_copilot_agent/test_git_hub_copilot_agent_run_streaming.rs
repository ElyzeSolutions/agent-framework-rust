use agent_framework_core::types::{
    AgentResponseUpdate, ContentKind, FinishReason, FunctionCall, FunctionResult, MergeMode, Role,
    UsageDetails,
};
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::copilot_sdk::SessionEvent;
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

use crate::common::{FakeCopilot, completes, delta, delta_of, error, event, idle, starts, stream};

/// The only part that this event becomes.
async fn part_of(one: Value) -> AgentResponseUpdate {
    let fake = FakeCopilot::saying([one, idle()]);
    let (mut parts, _) = in_time(stream(fake.agent().run("Hello"))).await.unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].contents.len(), 1);
    parts.remove(0)
}

fn call_of(part: &AgentResponseUpdate) -> &FunctionCall {
    part.contents[0].as_function_call().unwrap()
}

async fn result_of(data: Value) -> FunctionResult {
    let part = part_of(event("tool.execution_complete", &data)).await;
    assert_eq!(part.role, Some(Role::TOOL));
    let content = &part.contents[0];
    let raw = content.raw.get::<SessionEvent>().unwrap();
    assert_eq!(raw.data, data);
    content.as_function_result().unwrap().clone()
}

#[tokio::test]
async fn test_run_streaming_basic() {
    let part = part_of(delta("Hello")).await;
    assert_eq!(part.role, Some(Role::ASSISTANT));
    assert_eq!(part.text(), "Hello");
    assert_eq!(part.contents[0].merge_mode, Some(MergeMode::Append));
}

#[tokio::test]
async fn test_run_streaming_captures_assistant_usage_event() {
    let usage = json!({
        "model": "gpt-5.1-mini",
        "inputTokens": 10,
        "outputTokens": 4,
        "finishReason": "provider_specific_reason",
    });
    let fake = FakeCopilot::saying([delta("Hello"), event("assistant.usage", &usage), idle()]);
    let (_, answer) = in_time(stream(fake.agent().run("Hello"))).await.unwrap();
    assert_eq!(answer.text(), "Hello");
    let reason = FinishReason::from("provider_specific_reason".to_owned());
    assert_eq!(answer.finish_reason, Some(reason));
    let counts = UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 4)
        .with(UsageDetails::TOTAL, 14);
    assert_eq!(answer.usage_details, Some(counts));
    assert_eq!(answer.additional_properties["model"], "gpt-5.1-mini");
}

#[tokio::test]
async fn test_run_streaming_sums_usage_across_multiple_model_calls() {
    let usage = [1, 2, 3].map(|count| {
        let data = json!({
            "model": "gpt-5.1-mini",
            "inputTokens": count * 100,
            "outputTokens": count * 10,
        });
        event("assistant.usage", &data)
    });
    let steps = [delta("Hello")].into_iter().chain(usage).chain([idle()]);
    let fake = FakeCopilot::saying(steps);
    let (_, answer) = in_time(stream(fake.agent().run("Hello"))).await.unwrap();
    let counts = UsageDetails::new()
        .with(UsageDetails::INPUT, 600)
        .with(UsageDetails::OUTPUT, 60)
        .with(UsageDetails::TOTAL, 660);
    assert_eq!(answer.usage_details, Some(counts));
}

#[tokio::test]
async fn test_run_streaming_with_session() {
    let fake = FakeCopilot::saying([idle()]);
    let session = Session::new();
    in_time(stream(fake.agent().run("Hello").session(&session)))
        .await
        .unwrap();
    let id = session.service_id().unwrap();
    assert_eq!(id, fake.created()["sessionId"]);
}

#[tokio::test]
async fn test_run_streaming_error() {
    let fake = FakeCopilot::saying([error("Test error")]);
    let error = in_time(stream(fake.agent().run("Hello"))).await;
    let text = error.unwrap_err().to_string();
    assert!(text.contains("session error: Test error"), "{text}");
}

#[tokio::test]
async fn test_run_streaming_auto_starts() {
    let fake = FakeCopilot::saying([idle()]);
    let agent = fake.agent();
    assert!(!agent.is_started().await);
    in_time(stream(agent.run("Hello"))).await.unwrap();
    assert!(agent.is_started().await);
    assert_eq!(fake.commands().len(), 1);
}

#[tokio::test]
async fn test_run_streaming_tool_execution_start() {
    let one = starts("call_abc123", "get_weather", &json!({ "city": "Seattle" }));
    let part = part_of(one.clone()).await;
    assert_eq!(part.role, Some(Role::ASSISTANT));
    let call = call_of(&part);
    assert_eq!(call.call_id, "call_abc123");
    assert_eq!(call.name, "get_weather");
    let arguments = call.arguments.as_ref().unwrap().to_map();
    assert_eq!(Value::from(arguments), json!({ "city": "Seattle" }));
    assert!(call.hosted);
    let raw = part.contents[0].raw.get::<SessionEvent>().unwrap();
    assert_eq!(raw.data, one["data"]);
}

#[tokio::test]
async fn test_run_streaming_tool_execution_complete() {
    let data = json!({
        "toolCallId": "call_abc123",
        "success": true,
        "result": { "content": "Sunny, 72°F" },
    });
    let result = result_of(data).await;
    assert_eq!(result.call_id, "call_abc123");
    assert_eq!(result.result, Some("Sunny, 72°F".into()));
    assert_eq!(result.exception, None);
}

#[tokio::test]
async fn test_run_streaming_tool_execution_missing_fields() {
    let part = part_of(event("tool.execution_start", &json!({}))).await;
    let call = call_of(&part);
    assert_eq!(call.call_id, "");
    assert_eq!(call.name, "");
    assert_eq!(call.arguments, None);
}

#[tokio::test]
async fn test_run_streaming_tool_result_none() {
    let data = json!({ "toolCallId": "call_xyz", "success": true, "result": null });
    let result = result_of(data).await;
    assert_eq!(result.call_id, "call_xyz");
    assert_eq!(result.result, Some("".into()));
    assert_eq!(result.exception, None);
}

#[tokio::test]
async fn test_run_streaming_tool_execution_failure() {
    let data = json!({
        "toolCallId": "call_fail",
        "success": false,
        "result": { "content": "Error: connection timeout" },
        "error": { "message": "connection timeout" },
    });
    let result = result_of(data).await;
    assert_eq!(result.call_id, "call_fail");
    assert_eq!(result.result, Some("Error: connection timeout".into()));
    assert_eq!(result.exception.as_deref(), Some("connection timeout"));
}

#[tokio::test]
async fn test_run_streaming_tool_execution_failure_string_error() {
    let data = json!({
        "toolCallId": "call_fail2",
        "success": false,
        "result": { "content": "" },
        "error": "something went wrong",
    });
    let result = result_of(data).await;
    assert_eq!(result.call_id, "call_fail2");
    assert_eq!(result.exception.as_deref(), Some("something went wrong"));
}

#[tokio::test]
async fn test_run_streaming_tool_execution_success_with_error_field() {
    let data = json!({
        "toolCallId": "call_ok",
        "success": true,
        "result": { "content": "partial result" },
        "error": "some warning",
    });
    let result = result_of(data).await;
    assert_eq!(result.call_id, "call_ok");
    assert_eq!(result.result, Some("partial result".into()));
    assert_eq!(result.exception, None);
}

#[tokio::test]
async fn test_run_streaming_tool_complete_missing_fields() {
    let result = result_of(json!({})).await;
    assert_eq!(result.call_id, "");
    assert_eq!(result.result, Some("".into()));
    assert_eq!(result.exception, None);
}

#[tokio::test]
async fn test_run_streaming_tool_call_and_result_sequence() {
    let fake = FakeCopilot::saying([
        delta("Hello"),
        starts("call_001", "search", &json!({ "query": "weather" })),
        completes("call_001", "72°F and sunny"),
        delta_of("message-2", "The weather is sunny."),
        idle(),
    ]);
    let (parts, answer) = in_time(stream(fake.agent().run("What's the weather?")))
        .await
        .unwrap();
    let seen = parts.iter().map(|part| {
        let kind = match &part.contents[0].kind {
            ContentKind::Text(_) => "text",
            ContentKind::FunctionCall(_) => "function_call",
            ContentKind::FunctionResult(_) => "function_result",
            _ => "other",
        };
        (part.role.clone().unwrap(), kind)
    });
    let expected = [
        (Role::ASSISTANT, "text"),
        (Role::ASSISTANT, "function_call"),
        (Role::TOOL, "function_result"),
        (Role::ASSISTANT, "text"),
    ];
    assert_eq!(seen.collect::<Vec<_>>(), expected);
    assert_eq!(
        answer.messages.last().unwrap().text(),
        "The weather is sunny."
    );
}
