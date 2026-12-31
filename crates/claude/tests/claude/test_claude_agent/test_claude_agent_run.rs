use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::{FinishReason, UsageDetails};
use agent_framework_core::{AgentExt, Session};
use agent_framework_testkit::in_time;
use serde_json::json;

use crate::fake::{FakeClaude, assistant, result, text_delta, turn};

#[tokio::test]
async fn test_run_with_string_message() {
    let process = FreshProcess::start();
    let fake = FakeClaude::saying(turn("Hello!", "session-123"));
    let answer = in_time(fake.agent().run("Hello")).await.unwrap();
    assert_eq!(process.token(), Some(format!("v1.{:x}", 1_u128 << 62)));
    assert_eq!(answer.text(), "Hello!");
    assert_eq!(fake.prompts(), ["Hello"]);
}

#[tokio::test]
async fn test_run_captures_session_id() {
    let fake = FakeClaude::saying(turn("Response", "test-session-id"));
    let session = Session::new();
    in_time(fake.agent().run("Hello").session(&session))
        .await
        .unwrap();
    assert_eq!(session.service_id(), Some("test-session-id".into()));
}

#[tokio::test]
async fn test_run_captures_result_message_usage_and_finish_reason() {
    for (reason, expected) in [
        ("end_turn", FinishReason::STOP),
        ("pause_turn", "pause_turn".into()),
    ] {
        let usage = json!({
            "input_tokens": 42,
            "output_tokens": 18,
            "cache_creation_input_tokens": 3,
            "cache_read_input_tokens": 5,
        });
        let end = result(
            "test-session-id",
            &json!({ "stop_reason": reason, "usage": usage }),
        );
        let fake = FakeClaude::saying([text_delta("Response"), assistant("Response"), end]);
        let answer = in_time(fake.agent().run("Hello")).await.unwrap();

        assert_eq!(answer.finish_reason, Some(expected));
        // 42 + 3 + 5 = 50, and 50 + 18 = 68.
        let expected = UsageDetails::new()
            .with(UsageDetails::INPUT, 50)
            .with(UsageDetails::OUTPUT, 18)
            .with(UsageDetails::TOTAL, 68)
            .with(UsageDetails::CACHE_CREATION, 3)
            .with(UsageDetails::CACHE_READ, 5);
        assert_eq!(answer.usage_details, Some(expected));
    }
}

#[tokio::test]
async fn test_run_with_session() {
    let fake = FakeClaude::saying(turn("Response", "session-123"));
    let session = Session::new();
    session.set_service_id(Some("existing-session".into()));
    in_time(fake.agent().run("Hello").session(&session))
        .await
        .unwrap();
    let arguments = &fake.commands()[0].arguments;
    assert!(arguments.contains(&"--resume=existing-session".to_owned()));
}
