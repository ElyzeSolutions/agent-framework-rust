use agent_framework_core::types::{
    AgentResponseUpdate, ErrorKind, FinishReason, MergeMode, Role, UsageDetails,
};
use agent_framework_core::{AgentExt, AgentStream};
use agent_framework_testkit::in_time;
use futures_util::StreamExt;
use serde_json::json;

use crate::fake::{FakeClaude, assistant, result, text_delta};

async fn read(stream: &mut AgentStream) -> Vec<AgentResponseUpdate> {
    let mut updates = Vec::new();
    while let Some(update) = in_time(stream.next()).await {
        updates.push(update.unwrap());
    }
    updates
}

#[tokio::test]
async fn test_run_stream_yields_updates() {
    let end = result("stream-session", &json!({}));
    let parts = [
        text_delta("Streaming "),
        text_delta("response"),
        assistant("Streaming response"),
        end,
    ];
    let fake = FakeClaude::saying(parts);
    let updates = read(&mut fake.agent().run("Hello").stream()).await;
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0].role, Some(Role::ASSISTANT));
    assert_eq!(updates[0].text(), "Streaming ");
    assert_eq!(updates[1].text(), "response");
    for update in &updates {
        assert_eq!(update.contents[0].merge_mode, Some(MergeMode::Append));
    }
}

#[tokio::test]
async fn test_run_stream_final_response_captures_usage_and_finish_reason() {
    let usage = json!({ "input_tokens": 7, "output_tokens": 9 });
    let end = result(
        "stream-session",
        &json!({ "stop_reason": "max_tokens", "usage": usage }),
    );
    let text = "Streaming response";
    let fake = FakeClaude::saying([text_delta(text), assistant(text), end]);
    let mut stream = fake.agent().run("Hello").stream();
    let updates = read(&mut stream).await;
    let answer = in_time(stream.finish()).await.unwrap();

    let contents = updates.iter().flat_map(|update| &update.contents);
    let usage = contents
        .filter(|content| content.type_name() == "usage")
        .collect::<Vec<_>>();
    assert_eq!(usage[0].merge_mode, Some(MergeMode::Replace));
    assert_eq!(answer.finish_reason, Some(FinishReason::LENGTH));
    let expected = UsageDetails::new()
        .with(UsageDetails::INPUT, 7)
        .with(UsageDetails::OUTPUT, 9)
        .with(UsageDetails::TOTAL, 16);
    assert_eq!(answer.usage_details, Some(expected));
}

#[tokio::test]
async fn test_run_stream_raises_on_assistant_message_error() {
    let mut message = assistant("Error details from API");
    message["error"] = "invalid_request".into();
    let fake = FakeClaude::saying([message, result("error-session", &json!({}))]);
    let error = in_time(fake.agent().run("Hello").stream().finish())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Agent);
    let text = error.to_string();
    assert!(text.contains("Invalid request to Claude API"), "{text}");
    assert!(text.contains("Error details from API"), "{text}");
}

#[tokio::test]
async fn test_run_stream_raises_on_result_message_error() {
    let text = "Model 'claude-sonnet-4.5' not found";
    let end = json!({ "subtype": "error", "is_error": true, "result": text });
    let fake = FakeClaude::saying([result("error-session", &end)]);
    let error = in_time(fake.agent().run("Hello").stream().finish())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Agent);
    assert!(error.to_string().contains(text), "{error}");
}
