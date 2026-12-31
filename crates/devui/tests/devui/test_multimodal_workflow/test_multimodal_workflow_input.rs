//! Texts, images and files that go into an agent or a workflow.

use agent_framework_core::types::{Content, ContentKind, Message, Result};
use agent_framework_devui::input::{Approvals, is_message_list, read_input, read_workflow_input};
use agent_framework_workflows::WorkflowData;
use serde_json::{Value, json};

use crate::helpers::user_message;

const IMAGE: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==";

fn read(input: &Value) -> Result<Vec<Message>> {
    read_input(input, None, &Approvals::new())
}

/// The reading ends with the error for a message without a content.
fn is_refused<T>(result: Result<T>) {
    let text = result.err().unwrap().to_string();
    let expected = "did not contain any supported message content";
    assert!(text.contains(expected), "{text}");
}

fn fact<'a>(content: &'a Content, key: &str) -> &'a Value {
    &content.additional_properties[key]
}

fn is_own(content: &Content, kind: &str, detail: Option<&str>) {
    let own = fact(content, "openai");
    assert_eq!(own["content_type"], kind);
    assert_eq!(own.get("image_detail").and_then(Value::as_str), detail);
}

fn file_id(content: &Content) -> &str {
    match &content.kind {
        ContentKind::HostedFile(file) => &file.file_id,
        other => panic!("{other:?}"),
    }
}

#[test]
fn test_is_openai_multimodal_format_detects_message_format() {
    let good = json!([{ "role": "user", "content": [
        { "type": "input_text", "text": "Describe this image" },
        { "type": "input_image", "image_url": IMAGE, "detail": "high" },
    ] }]);
    assert!(is_message_list(&good));
    let bad = [
        json!({}),
        json!([]),
        json!("hello"),
        json!([{ "type": "other" }]),
        json!([{ "foo": "bar" }]),
    ];
    for input in bad {
        assert!(!is_message_list(&input), "{input}");
    }
}

#[test]
fn test_convert_openai_input_to_chat_message_with_image() {
    let messages = read(&user_message(&json!([
        { "type": "input_text", "text": "Describe this image" },
        { "type": "input_image", "image_url": IMAGE, "detail": "high" },
    ])));
    let messages = messages.unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].role.as_str(), "user");
    let contents = &messages[0].contents;
    assert_eq!(contents.len(), 2);
    assert_eq!(contents[0].as_text(), Some("Describe this image"));
    assert_eq!(contents[1].type_name(), "data");
    assert_eq!(contents[1].media_type(), Some("image/png"));
    assert_eq!(contents[1].as_media().unwrap().uri, IMAGE);
    assert_eq!(*fact(&contents[1], "detail"), "high");
}

#[test]
fn test_convert_openai_input_preserves_message_roles_and_boundaries() {
    let text = |kind: &str, text: &str| json!({ "type": kind, "text": text });
    let message =
        |role: &str, content: Value| json!({ "type": "message", "role": role, "content": content });
    let first = text("input_text", "First part");
    let second = text("input_text", "Second part");
    let output = text("output_text", "Assistant output");
    let generic = text("text", "Generic assistant text");
    let messages = read(&json!([
        { "role": "system", "content": "System guidance" },
        message("developer", json!([text("input_text", "Developer guidance")])),
        message("user", json!([first, second])),
        message("assistant", json!([output, generic])),
    ]));
    let messages = messages.unwrap();
    let show = |message: &Message| {
        let texts = message
            .contents
            .iter()
            .map(|content| content.as_text().unwrap());
        (
            message.role.as_str().to_owned(),
            texts.collect::<Vec<_>>().join("|"),
        )
    };
    let expected = [
        ("system", "System guidance"),
        ("developer", "Developer guidance"),
        ("user", "First part|Second part"),
        ("assistant", "Assistant output|Generic assistant text"),
    ];
    let expected = expected.map(|(role, text)| (role.to_owned(), text.to_owned()));
    assert_eq!(messages.iter().map(show).collect::<Vec<_>>(), expected);
}

#[test]
fn test_convert_openai_input_preserves_file_ids_and_canonical_media_types() {
    let photo = "https://example.com/photo.jpg?download=1";
    let messages = read(&user_message(&json!([
        { "type": "input_image", "image_url": photo, "detail": "low" },
        { "type": "input_image", "file_id": "file_image", "detail": "high" },
        { "type": "input_file", "file_id": "file_audio", "filename": "recording.mp3" },
        { "type": "input_file", "file_url": "https://example.com/recording.m4a" },
    ])));
    let messages = messages.unwrap();
    let contents = &messages[0].contents;
    assert_eq!(contents[0].media_type(), Some("image/jpeg"));
    is_own(&contents[0], "input_image", Some("low"));
    assert_eq!(*fact(&contents[0], "detail"), "low");
    assert_eq!(file_id(&contents[1]), "file_image");
    is_own(&contents[1], "input_image", Some("high"));
    assert_eq!(*fact(&contents[1], "openai_content_type"), "input_image");
    assert_eq!(*fact(&contents[1], "detail"), "high");
    assert_eq!(file_id(&contents[2]), "file_audio");
    is_own(&contents[2], "input_file", None);
    assert_eq!(contents[2].media_type(), Some("audio/mpeg"));
    is_own(&contents[3], "input_file", None);
    assert_eq!(contents[3].media_type(), Some("audio/mp4"));
}

fn unknown() -> Value {
    json!([{ "type": "unsupported_content", "value": "ignored" }])
}

#[test]
fn test_convert_openai_input_rejects_unsupported_only_content() {
    is_refused(read(&user_message(&unknown())));
}

#[test]
fn test_convert_openai_input_rejects_each_unsupported_only_message() {
    is_refused(read(&json!([
        { "type": "message", "role": "user", "content": "Valid message" },
        { "type": "message", "role": "assistant", "content": unknown() },
    ])));
}

#[test]
fn test_parse_workflow_input_rejects_unsupported_only_content() {
    let kinds = [Message::data_type()];
    is_refused(read_workflow_input(&user_message(&unknown()), &kinds, None));
}

#[test]
fn test_parse_workflow_input_handles_json_string_with_multimodal() {
    let input = user_message(&json!([
        { "type": "input_text", "text": "What is in this image?" },
        { "type": "input_image", "image_url": IMAGE },
    ]));
    let input = Value::String(input.to_string());
    let value = read_workflow_input(&input, &[Message::data_type()], None).unwrap();
    let message: Message = value.get().unwrap();
    assert_eq!(message.contents.len(), 2);
    assert_eq!(
        message.contents[0].as_text(),
        Some("What is in this image?")
    );
    assert_eq!(message.contents[1].type_name(), "data");
    assert_eq!(message.contents[1].media_type(), Some("image/png"));
}

#[test]
fn test_parse_workflow_input_still_handles_simple_dict() {
    let input = json!({ "text": "Hello world", "role": "user" });
    let input = Value::String(input.to_string());
    let value = read_workflow_input(&input, &[Message::data_type()], None).unwrap();
    assert_eq!(value.get(), Some(Message::user("Hello world")));
}
