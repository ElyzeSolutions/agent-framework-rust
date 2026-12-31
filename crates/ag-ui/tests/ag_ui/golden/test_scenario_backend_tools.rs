//! Tools that run on the server.

use agent_framework_ag_ui::AgUiOptions;

use crate::support::*;

async fn run(contents: &[Value]) -> Value {
    let messages = &user("What's the weather?")["messages"];
    let input = in_run("thread-tools", "run-tools", messages);
    play_stub(contents, AgUiOptions::new(), &input).await
}

async fn weather() -> Value {
    run(&[
        called("get_weather", "call-1", r#"{"city": "SF"}"#),
        gave("call-1", "72°F and sunny"),
        said("It's 72°F and sunny in SF!"),
    ])
    .await
}

#[tokio::test]
async fn test_tool_call_lifecycle_golden_sequence() {
    let expected = [
        "RUN_STARTED",
        // The message that the call belongs to. It has no text.
        "TEXT_MESSAGE_START",
        "TOOL_CALL_START",
        "TOOL_CALL_ARGS",
        "TOOL_CALL_END",
        "TOOL_CALL_RESULT",
        "TEXT_MESSAGE_END",
        "TEXT_MESSAGE_START",
        "TEXT_MESSAGE_CONTENT",
        "TEXT_MESSAGE_END",
        "MESSAGES_SNAPSHOT",
        "RUN_FINISHED",
    ];
    in_order(&weather().await, &expected);
}

#[tokio::test]
async fn test_tool_calls_balanced() {
    calls_balanced(&weather().await);
}

#[tokio::test]
async fn test_text_messages_balanced_with_tools() {
    texts_balanced(&weather().await);
}

#[tokio::test]
async fn test_tool_call_id_matches_result() {
    let events = weather().await;
    assert_eq!(first(&events, "TOOL_CALL_START")["toolCallId"], "call-1");
    assert_eq!(first(&events, "TOOL_CALL_RESULT")["toolCallId"], "call-1");
}

#[tokio::test]
async fn test_tool_result_content_preserved() {
    let result = first(&weather().await, "TOOL_CALL_RESULT");
    assert_eq!(result["content"], "72°F and sunny");
}

#[tokio::test]
async fn test_no_run_error_on_tool_flow() {
    let contents = [
        called("get_weather", "call-1", "{}"),
        gave("call-1", "72°F"),
    ];
    let events = run(&contents).await;
    no_error(&events);
    bookends(&events);
}

#[tokio::test]
async fn test_multiple_sequential_tool_calls() {
    let events = run(&[
        called("tool_a", "call-a", "{}"),
        gave("call-a", "result-a"),
        called("tool_b", "call-b", "{}"),
        gave("call-b", "result-b"),
        said("Done!"),
    ])
    .await;
    sound(&events);
    let starts = of_type(&events, "TOOL_CALL_START");
    assert_eq!(each(&starts, "toolCallName"), json!(["tool_a", "tool_b"]));
}

#[tokio::test]
async fn test_messages_snapshot_includes_tool_calls() {
    let roles = each(&messages_in(&weather().await), "role");
    assert_eq!(roles, json!(["user", "assistant", "tool", "assistant"]));
}
