use agent_framework_core::types::{Content, Role};
use agent_framework_core::{Tool, ToolChoice};
use agent_framework_media::realtime::{
    AudioFormat, ClientAction, ClientMessage, RealtimeItem, RealtimeResponseOptions,
};
use serde_json::json;

use crate::support::map;

fn item(text: &str) -> RealtimeItem {
    RealtimeItem::new(vec![Content::text(text)])
}

fn item_of(message: &ClientMessage) -> &RealtimeItem {
    match &message.action {
        ClientAction::AddItem { item, .. } => item,
        other => panic!("{other:?}"),
    }
}

fn audio_of(message: &ClientMessage) -> &Content {
    match &message.action {
        ClientAction::AppendAudio(audio) => audio,
        other => panic!("{other:?}"),
    }
}

#[test]
fn realtime_client_message_default_properties() {
    assert_eq!(ClientMessage::raw(map(json!({}))).id, None);
}

#[test]
fn realtime_client_message_properties_roundtrip() {
    let raw = map(json!({"type": "session.other"}));
    let message = ClientMessage::raw(raw.clone()).with_id("evt_001");
    assert_eq!(message.id.as_deref(), Some("evt_001"));
    assert!(matches!(message.action, ClientAction::Raw(event) if event == raw));
}

#[test]
fn conversation_item_create_message_constructor_sets_properties() {
    let item = item("Hello").with_id("item_1").with_role(Role::USER);
    let message = ClientMessage::add_item(item.clone());
    assert_eq!(item_of(&message), &item);
}

#[test]
fn conversation_item_create_message_properties_roundtrip() {
    let mut message = ClientMessage::add_item(item("Hello"));
    message.action = ClientAction::AddItem {
        item: item("World"),
        after: Some("item_1".to_owned()),
    };
    assert_eq!(item_of(&message), &item("World"));
}

#[test]
fn conversation_item_create_message_inherits_client_message() {
    let message = ClientMessage::add_item(item("Hello")).with_id("evt_create_1");
    assert_eq!(message.id.as_deref(), Some("evt_create_1"));
    assert_eq!(message.action.name(), "add_item");
}

#[test]
fn input_audio_buffer_append_message_constructor_sets_content() {
    let audio = Content::data([1, 2, 3], "audio/pcm");
    let message = ClientMessage::append_audio(audio.clone());
    assert_eq!(audio_of(&message), &audio);
}

#[test]
fn input_audio_buffer_append_message_properties_roundtrip() {
    let mut message = ClientMessage::append_audio(Content::data([1, 2, 3], "audio/pcm"));
    let later = Content::data([4, 5, 6], "audio/wav");
    message.action = ClientAction::AppendAudio(Box::new(later.clone()));
    assert_eq!(audio_of(&message), &later);
}

#[test]
fn input_audio_buffer_append_message_inherits_client_message() {
    let audio = Content::data([1, 2, 3], "audio/pcm");
    let message = ClientMessage::append_audio(audio).with_id("evt_append_1");
    assert_eq!(message.id.as_deref(), Some("evt_append_1"));
}

#[test]
fn input_audio_buffer_commit_message_constructor() {
    let message = ClientMessage::commit_audio();
    assert_eq!(message.id, None);
    assert!(matches!(message.action, ClientAction::CommitAudio));
}

#[test]
fn response_create_message_default_properties() {
    let options = RealtimeResponseOptions::default();
    assert!(options.items.is_none());
    assert!(options.output_format.is_none());
    assert!(options.voice.is_none());
    assert!(options.is_outside_conversation.is_none());
    assert!(options.instructions.is_none());
    assert!(options.max_output_tokens.is_none());
    assert!(options.metadata.is_empty());
    assert_eq!(options.output_modalities.len(), 0);
    assert!(options.tool_choice.is_none());
    assert!(options.tools.is_none());
}

#[test]
fn response_create_message_properties_roundtrip() {
    let tool = Tool::declaration("answer", "", json!({"type": "object"}));
    let options = RealtimeResponseOptions {
        items: Some(vec![item("Hello")]),
        output_format: Some(AudioFormat::new("audio/pcm", 16000)),
        voice: Some("alloy".to_owned()),
        is_outside_conversation: Some(true),
        instructions: Some("Be brief".to_owned()),
        max_output_tokens: Some(100),
        metadata: map(json!({"key": "value"})),
        output_modalities: vec!["text".to_owned(), "audio".to_owned()],
        tool_choice: Some(ToolChoice::AUTO),
        tools: Some(vec![tool.clone()]),
        ..RealtimeResponseOptions::default()
    };
    let message = ClientMessage::respond(options);
    let ClientAction::Respond(options) = message.action else {
        panic!("another action");
    };
    assert_eq!(options.items, Some(vec![item("Hello")]));
    assert_eq!(options.voice.as_deref(), Some("alloy"));
    assert_eq!(options.metadata["key"], "value");
    assert_eq!(options.output_modalities, ["text", "audio"]);
    assert!(options.tools.unwrap()[0].is_same(&tool));
}

#[test]
fn response_create_message_inherits_client_message() {
    let message = ClientMessage::respond(RealtimeResponseOptions::default()).with_id("evt_resp_1");
    assert_eq!(message.id.as_deref(), Some("evt_resp_1"));
}
