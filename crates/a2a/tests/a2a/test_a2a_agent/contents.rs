//! Between contents and parts.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::{A2ASession, base64_of, contents_from_parts, message_to_a2a};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, MergeMode, Message as OwnMessage,
    Result, Role as OwnRole,
};
use agent_framework_core::{AgentExt as _, Session};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::remote::*;

fn send(contents: Vec<Content>) -> Result<Message> {
    message_to_a2a(&user(contents), &A2ASession::default())
}

fn read(parts: &[Part]) -> Vec<Content> {
    contents_from_parts(parts, None).unwrap()
}

/// The kind of each part.
fn kinds(message: &Message) -> Vec<&'static str> {
    let kind = |part: &Part| match part.content {
        PartContent::Text(_) => "text",
        PartContent::Raw(_) => "raw",
        PartContent::Url(_) => "url",
        PartContent::Data(_) => "data",
    };
    message.parts.iter().map(kind).collect()
}

#[tokio::test]
async fn test_parse_messages_from_task_empty_artifacts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("test", "test", TaskState::Completed));
    assert_eq!(agent.run("Hello").await.unwrap().messages.len(), 0);
}

#[tokio::test]
async fn test_parse_messages_from_task_with_artifacts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(done(
        "test",
        &[("art-1", "Content 1"), ("art-2", "Content 2")],
    ));
    let messages = agent.run("Hello").await.unwrap().messages;
    let texts: Vec<_> = messages.iter().map(OwnMessage::text).collect();
    assert_eq!(texts, ["Content 1", "Content 2"]);
    assert!(messages.iter().all(|one| one.role == OwnRole::ASSISTANT));
}

#[tokio::test]
async fn test_parse_message_from_artifact() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let task = done("test", &[("test-artifact", "Artifact content")]);
    remote.add(task.clone());
    let answer = agent.run("Hello").await.unwrap();
    assert_eq!(answer.messages[0].role, OwnRole::ASSISTANT);
    assert_eq!(answer.messages[0].text(), "Artifact content");
    assert_eq!(
        answer.messages[0].message_id.as_deref(),
        Some("test-artifact")
    );
    assert_eq!(answer.raw.get::<Task>(), Some(&task));
}

#[test]
fn test_get_uri_data_valid_uri() {
    let uri = "data:application/json;base64,eyJ0ZXN0IjoidmFsdWUifQ==";
    assert_eq!(base64_of(uri).unwrap(), "eyJ0ZXN0IjoidmFsdWUifQ==");
}

#[test]
fn test_get_uri_data_invalid_uri() {
    let error = base64_of("not-a-valid-data-uri").unwrap_err();
    assert!(error.message().contains("Invalid data URI format"));
}

#[test]
fn test_parse_contents_from_a2a_conversion() {
    let contents = read(&[Part::text("First part"), Part::text("Second part")]);
    let texts: Vec<_> = contents.iter().map(Content::as_text).collect();
    assert_eq!(texts, [Some("First part"), Some("Second part")]);
}

/// Joins a snapshot behind an old text.
fn after_old_text(parts: &[Part]) -> (Vec<Content>, AgentResponse) {
    let contents = contents_from_parts(parts, Some(MergeMode::Replace)).unwrap();
    let modes: Vec<_> = contents.iter().map(|one| one.merge_mode).collect();
    assert_eq!(modes, [Some(MergeMode::Replace), Some(MergeMode::Append)]);
    let update = AgentResponseUpdate {
        role: Some(OwnRole::ASSISTANT),
        ..AgentResponseUpdate::new(contents.clone())
    };
    let updates = [AgentResponseUpdate::text_part("old"), update];
    (contents, AgentResponse::from_updates(updates).unwrap())
}

#[test]
fn test_parse_snapshot_contents_replaces_once_then_appends_text_parts() {
    let (_, answer) = after_old_text(&[Part::text("Choose "), Part::text("blue")]);
    assert_eq!(answer.text(), "Choose blue");
}

#[test]
fn test_parse_snapshot_contents_replaces_once_across_text_and_data_parts() {
    let data = || Part::data(json!({"choice": "blue"}));
    for parts in [
        [Part::text("Selected "), data()],
        [data(), Part::text(" selected")],
    ] {
        let (contents, answer) = after_old_text(&parts);
        let texts: String = contents.iter().filter_map(Content::as_text).collect();
        assert_eq!(answer.text(), texts);
    }
}

#[test]
fn test_prepare_message_for_a2a_with_error_content() {
    let message = send(vec![Content::error("Test error message")]).unwrap();
    assert_eq!(message.parts, [Part::text("Test error message")]);
}

#[test]
fn test_prepare_message_for_a2a_with_uri_content() {
    let file = Content::uri("http://example.com/file.pdf", Some("application/pdf")).unwrap();
    let message = send(vec![file]).unwrap();
    let part = Part::url("http://example.com/file.pdf").with_media_type("application/pdf");
    assert_eq!(message.parts, [part]);
}

#[test]
fn test_prepare_message_for_a2a_with_data_content() {
    let uri = "data:text/plain;base64,SGVsbG8gV29ybGQ=";
    let message = send(vec![Content::uri(uri, Some("text/plain")).unwrap()]).unwrap();
    let part = Part::raw(b"Hello World".to_vec()).with_media_type("text/plain");
    assert_eq!(message.parts, [part]);
}

#[test]
fn test_prepare_message_for_a2a_empty_contents_raises_error() {
    let error = send(Vec::new()).unwrap_err();
    assert!(error.message().contains("Message.contents is empty"));
}

#[test]
fn test_prepare_message_for_a2a_with_multiple_contents() {
    let message = send(vec![
        Content::text("Here's the analysis:"),
        Content::data(b"binary data", "application/octet-stream"),
        Content::uri("https://example.com/image.png", Some("image/png")).unwrap(),
        Content::text(r#"{"structured": "data"}"#),
    ]);
    // A text with JSON stays a text.
    assert_eq!(kinds(&message.unwrap()), ["text", "raw", "url", "text"]);
}

#[test]
fn test_prepare_message_for_a2a_forwards_context_id() {
    let message = OwnMessage::user("Continue the task")
        .with_property("a2a", json!({"trace_id": "trace-456"}));
    let sent = message_to_a2a(&message, &A2ASession::in_context("ctx-123")).unwrap();
    assert_eq!(sent.context_id.as_deref(), Some("ctx-123"));
    assert_eq!(sent.metadata, metadata(json!({"trace_id": "trace-456"})));
}

#[test]
fn test_prepare_message_for_a2a_warns_for_legacy_metadata() {
    let logs = Logs::start();
    let message = OwnMessage::user("Continue the task")
        .with_property("a2a_metadata", json!({"trace_id": "trace-legacy"}));
    let sent = message_to_a2a(&message, &A2ASession::default()).unwrap();
    assert_eq!(sent.metadata, metadata(json!({"trace_id": "trace-legacy"})));
    let warnings = logs.warnings();
    let is_told = |text: &String| text.contains("a2a_metadata") && text.contains("deprecated");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
}

#[test]
fn test_prepare_message_for_a2a_prefers_canonical_metadata() {
    let logs = Logs::start();
    let message = OwnMessage::user("Continue the task")
        .with_property("a2a", json!({"trace_id": "trace-canonical"}))
        .with_property("a2a_metadata", json!({"trace_id": "trace-legacy"}));
    let sent = message_to_a2a(&message, &A2ASession::default()).unwrap();
    assert_eq!(
        sent.metadata,
        metadata(json!({"trace_id": "trace-canonical"}))
    );
    assert_eq!(logs.warnings().len(), 0);
}

#[test]
fn test_prepare_message_for_a2a_uses_fallback_context_id() {
    let session = Session::new();
    session.set_service_id(Some(json!("session-ctx-1")));
    let message = OwnMessage::user("Hello");
    let sent = message_to_a2a(&message, &A2ASession::of(&session)).unwrap();
    assert_eq!(sent.context_id.as_deref(), Some("session-ctx-1"));
}

#[test]
fn test_prepare_message_for_a2a_a2a_session_context_id_takes_precedence() {
    let session = A2ASession::in_context("a2a-ctx").to_session();
    let message = OwnMessage::user("Hello");
    let sent = message_to_a2a(&message, &A2ASession::of(&session)).unwrap();
    assert_eq!(sent.context_id.as_deref(), Some("a2a-ctx"));
}

#[test]
fn test_parse_contents_from_a2a_with_data_part() {
    let mut part = Part::data(json!({"key": "value", "number": 42}));
    part.metadata = metadata(json!({"source": "test"}));
    let contents = read(&[part]);
    assert_eq!(contents.len(), 1);
    let read: Value = serde_json::from_str(contents[0].as_text().unwrap()).unwrap();
    assert_eq!(read, json!({"key": "value", "number": 42}));
    assert_eq!(contents[0].additional_properties["source"], "test");
}

#[test]
fn test_prepare_message_for_a2a_with_hosted_file() {
    let message = send(vec![Content::hosted_file("hosted://storage/document.pdf")]).unwrap();
    assert_eq!(message.parts, [Part::url("hosted://storage/document.pdf")]);
}

#[test]
fn test_parse_contents_from_a2a_with_hosted_file_uri() {
    let contents = read(&[Part::url("hosted://storage/document.pdf")]);
    assert_eq!(contents.len(), 1);
    let ContentKind::Uri(file) = &contents[0].kind else {
        panic!("not an address");
    };
    assert_eq!(file.uri, "hosted://storage/document.pdf");
    // The other agent named no type.
    assert_eq!(file.media_type.as_deref(), Some(""));
}

#[test]
fn test_parse_contents_from_a2a_raw_part_without_media_type_round_trips() {
    let contents = read(&[Part::raw(b"%PDF-1.7".to_vec()).with_filename("report.pdf")]);
    assert_eq!(contents[0].type_name(), "data");
    assert_eq!(contents[0].media_type(), Some("application/octet-stream"));
    let message = send(contents).unwrap();
    assert_eq!(
        message.parts[0].content,
        PartContent::Raw(b"%PDF-1.7".to_vec())
    );
    // Python loses the name of the file.
    assert_eq!(message.parts[0].filename.as_deref(), Some("report.pdf"));
}
