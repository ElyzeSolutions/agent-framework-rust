//! From an answer to events.

use agent_framework_a2a::{AnswerItem, ArtifactWriter, EventWriter as _};
use agent_framework_core::types::{AgentResponseUpdate, Content, JsonMap, Message as OwnMessage};
use agent_framework_testkit::Logs;

use super::*;
use crate::fake_agent::{assistant, part as update};
use crate::remote::user;

fn written(message: &OwnMessage) -> Vec<StreamResponse> {
    let mut writer = ArtifactWriter::new();
    let mut events = writer
        .write(AnswerItem::Message(message), &place())
        .unwrap();
    events.extend(writer.finish(&place()).unwrap());
    events
}

/// The only result of a message.
fn result(contents: Vec<Content>) -> TaskArtifactUpdateEvent {
    let events = written(&assistant(contents));
    assert_eq!(events.len(), 1);
    results(&events).remove(0)
}

#[test]
fn test_ignore_user_messages() {
    let message = user(vec![Content::text("User input")]);
    assert_eq!(written(&message).len(), 0);
}

#[test]
fn test_ignore_messages_with_no_contents() {
    assert_eq!(written(&assistant(Vec::new())).len(), 0);
}

#[test]
fn test_handle_text_content() {
    let result = result(vec![Content::text("Hello, this is a test message")]);
    assert_eq!(result.task_id, "task-123");
    assert_eq!(result.context_id, "ctx-123");
    let expected = Part::text("Hello, this is a test message");
    assert_eq!(result.artifact.parts, [expected]);
}

#[test]
fn test_handle_multiple_text_contents() {
    let texts = ["First message", "Second message"];
    let result = result(texts.map(Content::text).into());
    assert_eq!(result.artifact.parts, texts.map(Part::text));
}

#[test]
fn test_handle_data_content() {
    for data in [&b"test file data"[..], b""] {
        let result = result(vec![Content::data(data, "application/octet-stream")]);
        let part = Part::raw(data.to_vec()).with_media_type("application/octet-stream");
        assert_eq!(result.artifact.parts, [part]);
    }
}

#[test]
fn test_handle_uri_content() {
    let uri = "https://example.com/file.pdf";
    let content = Content::uri(uri, Some("application/pdf")).unwrap();
    let part = Part::url(uri).with_media_type("application/pdf");
    assert_eq!(result(vec![content]).artifact.parts, [part]);
}

#[test]
fn test_handle_mixed_content_types() {
    let uri = "https://example.com/reference.pdf";
    let result = result(vec![
        Content::text("Processing file..."),
        Content::data(b"file data", "application/octet-stream"),
        Content::uri(uri, Some("application/pdf")).unwrap(),
    ]);
    let kinds: Vec<_> = result
        .artifact
        .parts
        .iter()
        .map(|part| &part.content)
        .collect();
    let [
        PartContent::Text(_),
        PartContent::Raw(_),
        PartContent::Url(_),
    ] = kinds[..]
    else {
        panic!("wrong parts: {kinds:?}");
    };
}

#[test]
fn test_handle_with_additional_properties() {
    let message = assistant(vec![Content::text("Test message")])
        .with_property("custom_field", "custom_value")
        .with_property("priority", "high");
    let result = results(&written(&message)).remove(0);
    let expected = json!({"custom_field": "custom_value", "priority": "high"});
    assert_eq!(result.artifact.metadata, crate::remote::metadata(expected));
}

#[test]
fn test_handle_with_no_additional_properties() {
    let result = result(vec![Content::text("Test message")]);
    assert_eq!(result.artifact.metadata, None);
}

#[test]
fn test_parts_list_passed_to_new_agent_message() {
    let texts = ["Message 1", "Message 2"];
    assert_eq!(
        result(texts.map(Content::text).into()).artifact.parts.len(),
        2
    );
}

/// A message is no end of the task.
#[test]
fn test_task_state_always_working() {
    let events = written(&assistant(vec![Content::text("Any message")]));
    assert_eq!(states(&events).len(), 0);
    assert_eq!(results(&events).len(), 1);
}

#[test]
fn test_handle_agent_response_update_no_streamed_set() {
    let update = update(Some("msg-1"), "Streaming chunk");
    let events = ArtifactWriter::new().write(AnswerItem::Update(&update), &place());
    let result = results(&events.unwrap()).remove(0);
    assert_eq!(result.artifact.artifact_id, "msg-1");
    assert_eq!(result.append, None);
}

/// The results of two updates of one message.
fn two_updates() -> Vec<TaskArtifactUpdateEvent> {
    let mut writer = ArtifactWriter::new();
    let updates = ["Streaming chunk", "Next chunk"].map(|text| update(Some("msg-1"), text));
    let write =
        |update: &AgentResponseUpdate| writer.write(AnswerItem::Update(update), &place()).unwrap();
    results(&updates.iter().flat_map(write).collect::<Vec<_>>())
}

#[test]
fn test_handle_agent_response_update_first_time() {
    let results = two_updates();
    assert_eq!(results[0].artifact.artifact_id, "msg-1");
    assert_eq!(results[0].append, None);
}

#[test]
fn test_handle_agent_response_update_subsequent_time() {
    let results = two_updates();
    assert_eq!(results[1].artifact.artifact_id, "msg-1");
    assert_eq!(results[1].append, Some(true));
}

fn is_skipped_quietly(content: Content) {
    let logs = Logs::start();
    assert_eq!(written(&assistant(vec![content])).len(), 0);
    assert_eq!(logs.warnings().len(), 0);
}

#[test]
fn test_handle_unsupported_content_type() {
    let mut fields = JsonMap::new();
    fields.insert("type".to_owned(), "unknown".into());
    fields.insert("text".to_owned(), "Some text".into());
    is_skipped_quietly(Content::from_json(fields).unwrap());
}

#[test]
fn test_handle_intermediate_content_type() {
    is_skipped_quietly(Content::function_call("call-1", "tool", "{}"));
}
