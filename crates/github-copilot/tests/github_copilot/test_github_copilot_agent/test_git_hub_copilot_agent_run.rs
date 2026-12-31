use std::time::Duration;

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{FinishReason, Message, Role, UsageDetails};
use agent_framework_core::{AgentExt, Session};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::common::{FakeCopilot, event, idle, message};

#[tokio::test]
async fn test_run_string_message() {
    let process = FreshProcess::start();
    let fake = FakeCopilot::saying([message("Test response"), idle()]);
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(answer.messages[0].contents.len(), 1);
    assert_eq!(answer.text(), "Test response");
    assert_eq!(fake.prompts(), ["Hello"]);
    let marked = format!("v1.{:x}", 1_u128 << 64);
    assert_eq!(process.token(), Some(marked));
}

#[tokio::test]
async fn test_run_chat_message() {
    let fake = FakeCopilot::usual();
    let answer = in_time(fake.agent().run(Message::user("Hello"))).await;
    assert_eq!(answer.unwrap().messages.len(), 1);
    assert_eq!(fake.prompts(), ["Hello"]);
}

#[tokio::test]
async fn test_run_with_session() {
    let fake = FakeCopilot::usual();
    let session = Session::new();
    in_time(fake.agent().run("Hello").session(&session))
        .await
        .unwrap();
    let id = session.service_id().unwrap();
    assert_eq!(id, fake.created()["sessionId"]);
    assert_eq!(id, fake.sent("session.send")[0]["sessionId"]);
}

#[tokio::test]
async fn test_run_with_runtime_options() {
    let options = CopilotOptions {
        timeout: Some(Duration::from_secs(30)),
        ..CopilotOptions::default()
    };
    let agent = FakeCopilot::usual().agent();
    let answer = in_time(agent.run("Hello").value(options)).await.unwrap();
    assert_eq!(answer.text(), "Test response");
}

#[tokio::test]
async fn test_run_captures_assistant_usage_event() {
    let first = json!({
        "model": "claude-sonnet-4-5",
        "inputTokens": 120,
        "outputTokens": 40,
        "cacheReadTokens": 7,
        "cacheWriteTokens": 3,
        "reasoningTokens": 11,
        "finishReason": "stop",
    });
    let second = json!({
        "model": "gpt-5.1-mini",
        "inputTokens": 5,
        "outputTokens": 2,
        "finishReason": "length",
        "contentFilterTriggered": true,
    });
    let empty = json!({ "model": "gpt-5.1-mini" });
    let usage = [first, second, empty].map(|data| event("assistant.usage", &data));
    let fake = FakeCopilot::saying(usage.into_iter().chain([message("Test response"), idle()]));
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::CONTENT_FILTER));
    let counts = UsageDetails::new()
        .with(UsageDetails::INPUT, 125)
        .with(UsageDetails::OUTPUT, 42)
        .with(UsageDetails::TOTAL, 167)
        .with(UsageDetails::CACHE_READ, 7)
        .with(UsageDetails::CACHE_CREATION, 3)
        .with(UsageDetails::REASONING, 11);
    assert_eq!(answer.usage_details, Some(counts));
    assert_eq!(answer.additional_properties["model"], "gpt-5.1-mini");
    assert_eq!(answer.text(), "Test response");
}

#[tokio::test]
async fn test_run_empty_response() {
    let fake = FakeCopilot::saying([idle()]);
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(answer.messages.len(), 0);
}

#[tokio::test]
async fn test_run_auto_starts() {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    assert!(!agent.is_started().await);
    in_time(agent.run("Hello")).await.unwrap();
    assert!(agent.is_started().await);
    assert_eq!(fake.commands().len(), 1);
}
