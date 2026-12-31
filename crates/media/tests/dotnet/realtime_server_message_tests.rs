use agent_framework_core::types::{Content, Raw, Role, UsageDetails};
use agent_framework_media::realtime::{
    Answered, AnsweredItem, AudioFormat, Heard, Problem, RealtimeItem, ResponseStatus, Said,
    ServerBody, ServerMessage, ServerMessageKind,
};
use serde_json::json;

use crate::support::{map, usage};

/// The kind comes from the caller, and the body holds what the caller gave.
fn kind_of(kind: ServerMessageKind, body: ServerBody) -> ServerMessageKind {
    let message = ServerMessage::new(kind, body);
    assert_eq!(message.id, None);
    message.kind
}

#[test]
fn realtime_server_message_default_properties() {
    let message = ServerMessage::default();
    assert_eq!(message.kind, ServerMessageKind::RAW);
    assert_eq!(message.id, None);
    assert!(message.raw.is_empty());
    assert!(matches!(message.body, ServerBody::Raw));
}

#[test]
fn realtime_server_message_properties_roundtrip() {
    let mut message = ServerMessage::new("response_done", ServerBody::Raw).with_id("evt_001");
    message.raw = Raw::new(7_u8);
    assert_eq!(message.kind, ServerMessageKind::RESPONSE_DONE);
    assert_eq!(message.id.as_deref(), Some("evt_001"));
    assert_eq!(message.raw.get::<u8>(), Some(&7));
}

#[test]
fn error_message_constructor_sets_type() {
    let kind = kind_of(
        ServerMessageKind::ERROR,
        ServerBody::Problem(Problem::default()),
    );
    assert_eq!(kind.as_str(), "error");
}

#[test]
fn error_message_default_properties() {
    let problem = Problem::default();
    assert_eq!((problem.error, problem.cause_id), (None, None));
}

#[test]
fn error_message_properties_roundtrip() {
    let mut error = Content::error("Test error");
    error.as_error_mut().unwrap().error_details = Some("temperature".to_owned());
    let problem = Problem {
        error: Some(error.clone()),
        cause_id: Some("evt_bad".to_owned()),
    };
    let body = ServerBody::Problem(problem.clone());
    let message = ServerMessage::new(ServerMessageKind::ERROR, body).with_id("evt_err_1");
    assert_eq!(message.id.as_deref(), Some("evt_err_1"));
    assert!(matches!(message.body, ServerBody::Problem(it) if it == problem));
}

#[test]
fn input_audio_transcription_message_constructor_sets_type() {
    let kind = ServerMessageKind::INPUT_TRANSCRIPTION_COMPLETED;
    let body = ServerBody::Heard(Heard::default());
    assert_eq!(kind_of(kind.clone(), body), kind);
}

#[test]
fn input_audio_transcription_message_default_properties() {
    let heard = Heard::default();
    assert_eq!((heard.content_index, heard.item_id), (None, None));
    assert_eq!(
        (heard.text, heard.usage_details, heard.error),
        (None, None, None)
    );
}

#[test]
fn input_audio_transcription_message_properties_roundtrip() {
    let heard = Heard {
        content_index: Some(0),
        item_id: Some("item_audio_1".to_owned()),
        text: Some("Hello world".to_owned()),
        usage_details: Some(usage(&[
            (UsageDetails::INPUT, 10),
            (UsageDetails::OUTPUT, 20),
        ])),
        error: Some(Content::error("transcription error")),
    };
    let body = ServerBody::Heard(heard.clone());
    let message = ServerMessage::new(ServerMessageKind::INPUT_TRANSCRIPTION_COMPLETED, body);
    assert!(matches!(message.body, ServerBody::Heard(it) if it == heard));
}

#[test]
fn output_text_audio_message_constructor_sets_type() {
    let kind = ServerMessageKind::OUTPUT_TEXT_DELTA;
    assert_eq!(
        kind_of(kind.clone(), ServerBody::Said(Said::default())),
        kind
    );
}

#[test]
fn output_text_audio_message_default_properties() {
    let said = Said::default();
    assert_eq!((said.content_index, said.output_index), (None, None));
    assert_eq!((said.text, said.audio), (None, None));
    assert_eq!((said.item_id, said.response_id), (None, None));
}

#[test]
fn output_text_audio_message_properties_roundtrip() {
    let said = Said {
        content_index: Some(0),
        text: Some("Hello there!".to_owned()),
        item_id: Some("item_text_1".to_owned()),
        output_index: Some(0),
        response_id: Some("resp_1".to_owned()),
        audio: None,
    };
    let body = ServerBody::Said(said.clone());
    let message = ServerMessage::new(ServerMessageKind::OUTPUT_TEXT_DONE, body);
    assert_eq!(message.kind.as_str(), "output_text_done");
    assert!(matches!(message.body, ServerBody::Said(it) if it == said));
}

#[test]
fn response_created_message_constructor_sets_type() {
    let kind = ServerMessageKind::RESPONSE_CREATED;
    let body = ServerBody::Response(Box::default());
    assert_eq!(kind_of(kind.clone(), body), kind);
}

#[test]
fn response_created_message_default_properties() {
    let answered = Answered::default();
    assert_eq!((answered.output_format, answered.voice), (None, None));
    assert_eq!((answered.response_id, answered.status), (None, None));
    assert_eq!((answered.max_output_tokens, answered.error), (None, None));
    assert_eq!(answered.usage_details, None);
    assert!(answered.metadata.is_empty());
    assert!(answered.items.is_empty() && answered.output_modalities.is_empty());
}

#[test]
fn response_created_message_properties_roundtrip() {
    let item = RealtimeItem::new(vec![Content::text("response")]).with_id("item_1");
    let counts = usage(&[
        (UsageDetails::INPUT, 15),
        (UsageDetails::OUTPUT, 25),
        (UsageDetails::TOTAL, 40),
    ]);
    let answered = Answered {
        output_format: Some(AudioFormat::new("audio/pcm", 24000)),
        voice: Some("alloy".to_owned()),
        response_id: Some("resp_1".to_owned()),
        max_output_tokens: Some(1000),
        metadata: map(json!({"key": "value"})),
        items: vec![item.clone()],
        output_modalities: vec!["text".to_owned()],
        status: Some("completed".into()),
        error: Some(Content::error("response error")),
        usage_details: Some(counts.clone()),
    };
    let body = ServerBody::Response(Box::new(answered));
    let message = ServerMessage::new(ServerMessageKind::RESPONSE_DONE, body);
    let ServerBody::Response(answered) = message.body else {
        panic!("another body");
    };
    assert_eq!(answered.status, Some(ResponseStatus::COMPLETED));
    assert_eq!(answered.items, [item]);
    assert_eq!(answered.usage_details, Some(counts));
    assert_eq!(answered.metadata["key"], "value");
}

#[test]
fn response_output_item_message_constructor_sets_type() {
    let kind = ServerMessageKind::RESPONSE_ITEM_DONE;
    let body = ServerBody::Item(AnsweredItem::default());
    assert_eq!(kind_of(kind.clone(), body), kind);
}

#[test]
fn response_output_item_message_default_properties() {
    let item = AnsweredItem::default();
    assert_eq!(
        (item.response_id, item.output_index, item.item),
        (None, None, None)
    );
}

#[test]
fn response_output_item_message_properties_roundtrip() {
    let item = RealtimeItem::new(vec![Content::text("output")])
        .with_id("item_out_1")
        .with_role(Role::ASSISTANT);
    let answered = AnsweredItem {
        response_id: Some("resp_1".to_owned()),
        output_index: Some(0),
        item: Some(item),
    };
    let body = ServerBody::Item(answered.clone());
    let message = ServerMessage::new(ServerMessageKind::RESPONSE_ITEM_DONE, body);
    assert!(matches!(message.body, ServerBody::Item(it) if it == answered));
}
