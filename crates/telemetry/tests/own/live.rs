//! Several answers and a reader that leaves, in a live session.

use agent_framework_core::telemetry::names;
use agent_framework_core::types::Content;
use agent_framework_media::realtime::{
    Answered, AnsweredItem, RealtimeItem, RealtimeRequest, Said, ServerBody, ServerMessage,
    ServerMessageKind as Kind,
};
use agent_framework_testkit::{Recorder, Recording};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::media::{Fake, call, live};

fn said(kind: Kind, answer: &str, text: &str) -> ServerMessage {
    let said = Said {
        response_id: Some(answer.to_owned()),
        text: Some(text.to_owned()),
        ..Said::default()
    };
    ServerMessage::new(kind, ServerBody::Said(said))
}

fn done(answer: &str) -> ServerMessage {
    let answer = Answered {
        response_id: Some(answer.to_owned()),
        ..Answered::default()
    };
    ServerMessage::new(Kind::RESPONSE_DONE, ServerBody::Response(Box::new(answer)))
}

/// Reads so many messages and drops the reader.
async fn read(messages: Vec<ServerMessage>, count: usize) -> Recording {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[("ENABLE_SENSITIVE_DATA", "true")]);
    let request = RealtimeRequest {
        call: call(&telemetry.unwrap()),
        ..RealtimeRequest::default()
    };
    let client = live(Fake::new(messages.into_iter().map(Ok)));
    let session = client.open(request).await.unwrap();
    let stream = session.receive();
    assert_eq!(stream.take(count).count().await, count);
    recording
}

/// Each answer has only its own words, also when two come at the same time.
#[tokio::test]
async fn answers_at_the_same_time_stay_apart() {
    let words = Kind::OUTPUT_TRANSCRIPTION_DELTA;
    let messages = vec![
        said(words.clone(), "one", "Good "),
        said(words.clone(), "two", "Bad "),
        said(words.clone(), "one", "morning"),
        said(Kind::OUTPUT_AUDIO_DELTA, "one", ""),
        said(Kind::OUTPUT_AUDIO_DELTA, "one", ""),
        done("one"),
        said(words, "two", "night"),
        done("two"),
    ];
    let recording = read(messages, 8).await;
    let spans = recording.spans();
    let ids: Vec<_> = spans
        .iter()
        .map(|span| span.get(names::RESPONSE_ID).unwrap())
        .collect();
    assert_eq!(ids, ["one", "two"]);
    let message = |kind, text| {
        let part = json!({"type": kind, "content": text});
        json!({"role": "assistant", "parts": [part]})
    };
    let first = spans[0].json(names::OUTPUT_MESSAGES).unwrap();
    let first = first.as_array().unwrap();
    assert_eq!(first.len(), 2);
    // Sound is only named, one time.
    assert!(first.contains(&message("audio", "[audio data]")));
    assert!(first.contains(&message("output_transcription", "Good morning")));
    let second = spans[1].json(names::OUTPUT_MESSAGES).unwrap();
    assert_eq!(
        second,
        json!([message("output_transcription", "Bad night")])
    );
}

/// The span ends with the words so far, and it is no error.
#[tokio::test]
async fn a_reader_that_leaves_ends_the_answer() {
    let kind = Kind::OUTPUT_TEXT_DELTA;
    let messages = vec![
        said(kind.clone(), "one", "Hel"),
        said(kind, "one", "lo"),
        done("one"),
    ];
    let recording = read(messages, 2).await;
    let span = recording.span("realtime amazingmodel");
    assert!(span.is_closed && !span.is_error());
    let messages = span.json(names::OUTPUT_MESSAGES).unwrap();
    assert_eq!(messages[0]["parts"][0]["content"], "Hello");
}

/// A part of an item, with its id.
fn part(kind: Kind, item: &str, text: &str) -> ServerMessage {
    let said = Said {
        response_id: Some("one".to_owned()),
        item_id: Some(item.to_owned()),
        text: Some(text.to_owned()),
        ..Said::default()
    };
    ServerMessage::new(kind, ServerBody::Said(said))
}

fn item(id: &str, text: &str) -> ServerMessage {
    let item = AnsweredItem {
        response_id: Some("one".to_owned()),
        output_index: None,
        item: Some(RealtimeItem::new(vec![Content::text(text)]).with_id(id)),
    };
    ServerMessage::new(Kind::RESPONSE_ITEM_DONE, ServerBody::Item(item))
}

/// An answer can have several items. Each one has its words one time.
#[tokio::test]
async fn each_item_is_in_the_span_one_time() {
    for messages in [
        vec![
            part(Kind::OUTPUT_TEXT_DONE, "a", "First"),
            item("a", "First"),
            item("b", "Second"),
        ],
        // No end of the text comes before the end of the item.
        vec![
            part(Kind::OUTPUT_TEXT_DELTA, "a", "Fir"),
            item("a", "First"),
            item("b", "Second"),
        ],
        vec![
            part(Kind::OUTPUT_TEXT_DELTA, "a", "Fir"),
            part(Kind::OUTPUT_TEXT_DELTA, "b", "Sec"),
            item("a", "First"),
            item("b", "Second"),
        ],
    ] {
        let messages = messages.into_iter().chain([done("one")]);
        let messages: Vec<_> = messages.collect();
        let count = messages.len();
        let recording = read(messages, count).await;
        let span = recording.span("realtime amazingmodel");
        let messages = span.json(names::OUTPUT_MESSAGES).unwrap();
        let texts = messages.as_array().unwrap().iter();
        let texts: Vec<_> = texts.map(|it| it["parts"][0]["content"].clone()).collect();
        assert_eq!(texts, ["First", "Second"]);
    }
}
