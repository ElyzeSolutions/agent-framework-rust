//! Text, refusals and errors.

use agent_framework_types::{
    AgentResponseUpdate, ChatResponseUpdate, Content, ErrorContent, Message, Raw, Role, TextContent,
};
use serde_json::json;

use super::{read, reread};

#[test]
fn test_text_content_positional() {
    let mut content = Content::text("Hello, world!").with_property("version", 1);
    content.raw = Raw::new("Hello, world!");

    assert_eq!(content.type_name(), "text");
    assert_eq!(content.as_text(), Some("Hello, world!"));
    assert_eq!(content.raw.get::<&str>(), Some(&"Hello, world!"));
    assert_eq!(content.additional_properties["version"], 1);
}

#[test]
fn test_text_content_keyword() {
    let text = "Hello, world!".to_owned();
    let mut content = Content::from(TextContent { text }).with_property("version", 1);
    content.raw = Raw::new("Hello, world!");

    assert_eq!(content.type_name(), "text");
    assert_eq!(content.as_text(), Some("Hello, world!"));
    assert_eq!(content.raw.get::<&str>(), Some(&"Hello, world!"));
    assert_eq!(content.additional_properties["version"], 1);
}

#[test]
fn test_marked_refusal_text_is_visible_and_serializable() {
    let text = "I cannot help with that.";
    let refusal = || Content::text(text).with_property("model_output_kind", "refusal");
    let mut content = refusal();
    content.raw = Raw::new(json!({"type": "refusal"}));
    let message = Message::new(Role::ASSISTANT, vec![content.clone()]);
    let chat_update = ChatResponseUpdate::new(vec![content.clone()]);
    let agent_update = AgentResponseUpdate::new(vec![content.clone()]);

    assert_eq!(content.type_name(), "text");
    assert_eq!(content.to_string(), text);
    assert_eq!(message.text(), text);
    assert_eq!(chat_update.text(), text);
    assert_eq!(agent_update.text(), text);
    assert_eq!(
        serde_json::to_value(&content).unwrap(),
        json!({"type": "text", "text": text, "additional_properties": {"model_output_kind": "refusal"}})
    );
    assert_eq!(reread(&content), refusal());
}

#[test]
fn test_error_content_str() {
    let full = ErrorContent {
        message: Some("Oops".into()),
        error_code: Some("E1".into()),
        error_details: None,
    };
    assert_eq!(Content::from(full).to_string(), "Error E1: Oops");
    assert_eq!(Content::error("Oops").to_string(), "Oops");
    assert_eq!(
        Content::from(ErrorContent::default()).to_string(),
        "Unknown error"
    );
}

/// The last check of Python, the join of two empty texts, belongs to the tests of the join.
#[test]
fn test_text_content_without_text_stores_empty_string() {
    assert_eq!(Content::from(TextContent::default()).as_text(), Some(""));
    assert_eq!(read(json!({"type": "text"})).as_text(), Some(""));
    assert_eq!(
        read(json!({"type": "text", "text": null})).as_text(),
        Some("")
    );

    let reasoning = read(json!({"type": "text_reasoning"}));
    assert_eq!(reasoning.as_reasoning().unwrap().text, None);
}
