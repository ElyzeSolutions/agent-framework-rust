use super::*;

use agent_framework_core::AgentStream;
use agent_framework_core::types::{AgentResponseUpdate, Error, Result};
use agent_framework_testkit::{agent_update, in_time};
use futures_util::{StreamExt as _, stream};

fn text(text: &str) -> AgentResponseUpdate {
    agent_update(None, vec![Content::text(text)])
}

fn photo() -> AgentResponseUpdate {
    agent_update(None, vec![cat()])
}

fn message() -> StreamedMessage {
    StreamedMessage::new(1, 42)
}

fn answer(updates: Vec<Result<AgentResponseUpdate>>) -> AgentStream {
    AgentStream::from_updates(stream::iter(updates), AgentResponse::from_updates)
}

async fn try_render(
    stream: AgentStream,
    message: StreamedMessage,
) -> Vec<Result<TelegramOperation>> {
    in_time(telegram_from_streaming_run(stream, message).collect()).await
}

async fn render(
    updates: Vec<AgentResponseUpdate>,
    message: StreamedMessage,
) -> Vec<TelegramOperation> {
    let updates = updates.into_iter().map(Ok).collect();
    let operations = try_render(answer(updates), message).await;
    operations.into_iter().map(Result::unwrap).collect()
}

#[tokio::test]
async fn test_accumulates_text_across_updates() {
    let operations = render(vec![text("hel"), text("lo")], message()).await;
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[0].method, "editMessageText");
    let expected = json!({"chat_id": 1, "message_id": 42, "text": "hel"});
    assert_eq!(operations[0].payload, payload(expected));
    assert_eq!(operations[1].payload["text"], "hello");
}

#[tokio::test]
async fn test_final_edit_includes_parse_mode() {
    let mut message = message();
    message.parse_mode = Some("MarkdownV2".to_owned());
    let operations = render(vec![text("hi")], message).await;
    assert!(!operations[0].payload.contains_key("parse_mode"));
    let last = operations.last().unwrap();
    assert_eq!(last.method, "editMessageText");
    assert_eq!(last.payload["parse_mode"], "MarkdownV2");
    assert_eq!(last.payload["text"], "hi");
}

#[tokio::test]
async fn test_edit_matching_initial_placeholder_is_omitted() {
    let mut message = message();
    message.initial_text = Some("...".to_owned());
    let operations = render(vec![text("..."), text("done")], message).await;
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0].payload["text"], "...done");
}

#[tokio::test]
async fn test_final_text_is_truncated() {
    let long = "y".repeat(TELEGRAM_MAX_TEXT_LENGTH + 200);
    let operations = render(vec![text(&long)], message()).await;
    assert_ne!(operations, []);
    for operation in operations {
        let text = operation.payload["text"].as_str().unwrap();
        assert!(text.len() <= TELEGRAM_MAX_TEXT_LENGTH);
    }
}

#[tokio::test]
async fn test_images_from_final_response_render_as_send_photo() {
    let mut operations = render(vec![photo()], message()).await;
    operations.retain(|operation| operation.method == "sendPhoto");
    assert_eq!(operations.len(), 1);
    let expected = json!({"chat_id": 1, "photo": "https://example.com/cat.png"});
    assert_eq!(operations[0].payload, payload(expected));
}

#[tokio::test]
async fn test_no_text_and_no_image_falls_back_to_no_response() {
    let operations = render(vec![], message()).await;
    assert_eq!(operations.len(), 1);
    assert_eq!(operations[0].payload["text"], "(no response)");
}

#[tokio::test]
async fn test_image_only_final_response_skips_text_edit() {
    let operations = render(vec![photo()], message()).await;
    assert_eq!(operations[0].method, "deleteMessage");
    let expected = json!({"chat_id": 1, "message_id": 42});
    assert_eq!(operations[0].payload, payload(expected));
    assert_eq!(operations[1].method, "sendPhoto");
}

#[tokio::test]
async fn test_error_during_iteration_propagates() {
    let updates = vec![Ok(text("partial")), Err(Error::other("upstream blew up"))];
    let mut operations = try_render(answer(updates), message()).await;
    let error = operations.pop().unwrap().unwrap_err();
    assert!(error.to_string().contains("upstream blew up"));
    assert_eq!(operations.len(), 1);
}

#[tokio::test]
async fn test_error_during_finalization_propagates() {
    let updates = stream::iter([Ok(text("partial"))]);
    let finish = |_| Err(Error::other("finalizer blew up"));
    let stream = AgentStream::from_updates(updates, finish);
    let mut operations = try_render(stream, message()).await;
    let error = operations.pop().unwrap().unwrap_err();
    assert!(error.to_string().contains("finalizer blew up"));
}
