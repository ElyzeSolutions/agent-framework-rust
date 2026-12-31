//! A chat without tools.

use agent_framework_ag_ui::AgUiOptions;

use crate::support::*;

async fn chat(texts: &[&str]) -> Value {
    let contents: Vec<_> = texts.iter().map(|text| said(text)).collect();
    let input = in_run("thread-chat", "run-chat", &user("Hello")["messages"]);
    play_stub(&contents, AgUiOptions::new(), &input).await
}

#[tokio::test]
async fn test_basic_chat_golden_event_sequence() {
    let expected = [
        "RUN_STARTED",
        "TEXT_MESSAGE_START",
        "TEXT_MESSAGE_CONTENT",
        "TEXT_MESSAGE_END",
        "MESSAGES_SNAPSHOT",
        "RUN_FINISHED",
    ];
    exactly(&chat(&["Hi there!"]).await, &expected);
}

#[tokio::test]
async fn test_basic_chat_bookends() {
    bookends(&chat(&["reply"]).await);
}

#[tokio::test]
async fn test_basic_chat_text_messages_balanced() {
    texts_balanced(&chat(&["reply"]).await);
}

#[tokio::test]
async fn test_basic_chat_no_errors() {
    no_error(&chat(&["reply"]).await);
}

#[tokio::test]
async fn test_basic_chat_message_id_consistency() {
    let events = chat(&["reply"]).await;
    let start = first(&events, "TEXT_MESSAGE_START");
    let content = first(&events, "TEXT_MESSAGE_CONTENT");
    let end = first(&events, "TEXT_MESSAGE_END");
    assert_eq!(start["messageId"], content["messageId"]);
    assert_eq!(start["messageId"], end["messageId"]);
}

#[tokio::test]
async fn test_multi_chunk_text_golden_sequence() {
    let events = chat(&["Hello ", "world!"]).await;
    let expected = [
        "RUN_STARTED",
        "TEXT_MESSAGE_START",
        "TEXT_MESSAGE_CONTENT",
        "TEXT_MESSAGE_CONTENT",
        "TEXT_MESSAGE_END",
        "MESSAGES_SNAPSHOT",
        "RUN_FINISHED",
    ];
    exactly(&events, &expected);
    texts_balanced(&events);
}

#[tokio::test]
async fn test_messages_snapshot_contains_assistant_reply() {
    let messages = messages_in(&chat(&["Hello there"]).await);
    let mut answers = items(&messages).filter(|message| message["role"] == "assistant");
    assert!(answers.any(|message| has(&message["content"], "Hello there")));
}

#[tokio::test]
async fn test_empty_messages_produces_start_and_finish() {
    let input = in_run("t1", "r1", &json!([]));
    let events = play_stub(&[said("reply")], AgUiOptions::new(), &input).await;
    bookends(&events);
    assert_eq!(of_type(&events, "TEXT_MESSAGE_START"), json!([]));
}
