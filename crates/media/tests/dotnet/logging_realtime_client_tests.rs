use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_media::Layers;
use agent_framework_media::realtime::{
    ClientMessage, RealtimeClient, RealtimeOptions, RealtimeRequest, RealtimeSession, Said,
    ServerBody, ServerMessage,
};
use agent_framework_testkit::Logs;
use tracing::Level;

use crate::support::{FakeRealtime, FakeSession, split};

async fn open(session: FakeSession) -> Arc<dyn RealtimeSession> {
    let client = Layers::<dyn RealtimeClient>::new(FakeRealtime::new(session))
        .logged()
        .build();
    client.open(RealtimeRequest::default()).await.unwrap()
}

/// Sends one message, and gives the lines with content and the lines without it.
async fn sent(message: ClientMessage) -> (Vec<String>, Vec<String>) {
    let session = open(FakeSession::default()).await;
    let logs = Logs::start();
    session.send(message).await.unwrap();
    let (with_content, without) = split(logs.lines());
    assert_eq!(without.len(), 2, "{without:?}");
    assert!(without[0].contains("A message to the live session."));
    assert!(without[1].contains("is sent"));
    assert_eq!(with_content.len(), 1, "{with_content:?}");
    (with_content, without)
}

fn helpful() -> ClientMessage {
    ClientMessage::update_session(RealtimeOptions {
        instructions: Some("Be helpful".to_owned()),
        ..RealtimeOptions::default()
    })
}

#[tokio::test]
async fn send_async_session_update_message_logs_invocation_and_completion() {
    let (with_content, without) = sent(helpful()).await;
    assert!(with_content[0].contains("Be helpful"));
    assert!(!without.concat().contains("Be helpful"));
}

#[tokio::test]
async fn send_async_logs_invocation_and_completion() {
    let (with_content, _) = sent(ClientMessage::commit_audio().with_id("test-event-123")).await;
    assert!(with_content[0].contains("test-event-123"));
}

fn said(text: &str) -> ServerMessage {
    let said = Said {
        text: Some(text.to_owned()),
        audio: Some(Content::data([1, 2, 3], "audio/pcm")),
        ..Said::default()
    };
    ServerMessage::new("output_text_delta", ServerBody::Said(said))
}

#[tokio::test]
async fn get_streaming_response_async_logs_messages_received() {
    let session = open(FakeSession::saying([said("blue"), said("whale")])).await;
    let logs = Logs::start();
    session.receive().finish().await.unwrap();
    let (with_content, without) = split(logs.lines());
    assert_eq!(without.len(), 4, "{without:?}");
    assert!(!without.concat().contains("blue"));
    assert_eq!(with_content.len(), 2, "{with_content:?}");
    assert!(with_content[0].contains("blue") && with_content[1].contains("whale"));
    // The sound is not in the log.
    assert!(!with_content.concat().contains("AQID"));
}

/// The last line after a failure of this kind, when this message is sent, or when the program reads.
async fn last_line(kind: ErrorKind, message: Option<ClientMessage>) -> (Level, String) {
    let error = Error::new(kind, "private-value");
    let session = open(FakeSession::failing(error)).await;
    let logs = Logs::start();
    let end = match message {
        Some(message) => session.send(message).await,
        None => session.receive().finish().await,
    };
    assert_eq!(end.unwrap_err().kind(), kind);
    let mut lines = logs.lines();
    assert!(!lines.iter().any(|(_, line)| line.contains("private-value")));
    lines.pop().unwrap()
}

async fn logs_cancellation(message: Option<ClientMessage>) {
    let (level, line) = last_line(ErrorKind::Cancelled, message).await;
    assert_eq!(level, Level::DEBUG);
    assert!(line.contains("was stopped"), "{line}");
}

async fn logs_errors(message: Option<ClientMessage>) {
    let (level, line) = last_line(ErrorKind::Integration, message).await;
    assert_eq!(level, Level::WARN);
    assert!(line.contains("failed"), "{line}");
}

#[tokio::test]
async fn send_async_logs_cancellation() {
    logs_cancellation(Some(ClientMessage::commit_audio())).await;
}

#[tokio::test]
async fn send_async_logs_errors() {
    logs_errors(Some(ClientMessage::commit_audio())).await;
}

#[tokio::test]
async fn send_async_session_update_message_logs_cancellation() {
    logs_cancellation(Some(helpful())).await;
}

#[tokio::test]
async fn send_async_session_update_message_logs_errors() {
    logs_errors(Some(helpful())).await;
}

#[tokio::test]
async fn get_streaming_response_async_logs_cancellation() {
    logs_cancellation(None).await;
}

#[tokio::test]
async fn get_streaming_response_async_logs_errors() {
    logs_errors(None).await;
}
