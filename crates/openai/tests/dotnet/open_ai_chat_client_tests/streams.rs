//! Streamed answers, as real services sent them.
//!
//! .NET gives an update for a piece that says nothing. Here there is none, as in Python.

use agent_framework_core::types::{ChatResponseUpdate, FinishReason, Role, UsageDetails};
use agent_framework_openai::completions::ReasoningField;
use agent_framework_openai::request::OpenAi;
use serde_json::{Value, json};

use crate::answers::Read;
use crate::completions::stream_with;

fn read(events: &str) -> Read {
    stream_with(OpenAi, events.to_owned())
}

fn live_text(read: &Read) -> String {
    read.updates.iter().map(ChatResponseUpdate::text).collect()
}

/// The first counts of an answer, in the order input, output, total, cache, reasoning.
fn counts(read: &Read) -> [Option<i64>; 5] {
    let usage = read.answer().usage_details.as_ref().unwrap();
    [
        UsageDetails::INPUT,
        UsageDetails::OUTPUT,
        UsageDetails::TOTAL,
        UsageDetails::CACHE_READ,
        UsageDetails::REASONING,
    ]
    .map(|name| usage.get(name))
}

#[test]
fn basic_request_response_streaming() {
    let read = read(include_str!("basic.sse"));
    let text = "Hello! How can I assist you today?";
    assert_eq!(live_text(&read), text);
    assert_eq!(read.answer().text(), text);
    assert_eq!(read.updates.len(), 12);
    let id = Some("chatcmpl-ADxFKtX6xIwdWRN42QvBj2u1RZpCK");
    for update in &read.updates {
        assert_eq!(update.response_id.as_deref(), id);
        assert_eq!(update.message_id.as_deref(), id);
        let created = "2024-10-02T17:16:10.000000Z";
        assert_eq!(update.created_at.as_deref(), Some(created));
        assert_eq!(update.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
        assert_eq!(update.role, Some(Role::ASSISTANT));
    }
    assert_eq!(read.answer().finish_reason, Some(FinishReason::STOP));
    assert_eq!(
        counts(&read),
        [Some(8), Some(9), Some(17), Some(5), Some(90)]
    );
    let usage = read.answer().usage_details.as_ref().unwrap();
    assert_eq!(usage.get("prompt/audio_tokens"), Some(123));
    assert_eq!(usage.get("completion/audio_tokens"), Some(456));
}

/// .NET waits for the whole call. Here each piece arrives at once, and the final answer has one call.
#[test]
fn function_call_content_streaming() {
    let read = read(include_str!("call.sse"));
    assert_eq!(live_text(&read), "");
    let answer = read.answer();
    assert_eq!(answer.finish_reason, Some(FinishReason::TOOL_CALLS));
    let contents = read.contents();
    let [content] = contents.as_slice() else {
        panic!("{contents:?}")
    };
    let call = content.as_function_call().unwrap();
    assert_eq!(call.call_id, "call_F9ZaqPWo69u0urxAhVt8meDW");
    assert_eq!(call.name, "GetPersonAge");
    let arguments = Value::Object(call.arguments_map());
    assert_eq!(arguments, json!({"personName": "Alice"}));
    assert_eq!(
        counts(&read),
        [Some(61), Some(16), Some(77), Some(0), Some(90)]
    );
}

#[test]
fn streaming_response_model_id_ignores_empty_chunks() {
    let read = read(include_str!("model.sse"));
    let [text, end] = read.updates.as_slice() else {
        panic!("{:?}", read.updates)
    };
    for update in [text, end] {
        assert_eq!(update.model.as_deref(), Some("gpt-4o-mini-2024-07-18"));
        assert_eq!(update.response_id.as_deref(), Some("chatcmpl-test"));
    }
    assert_eq!(text.text(), "Hello!");
    assert_eq!(end.finish_reason, Some(FinishReason::STOP));
}

#[test]
fn streaming_null_delta_content_filter_chunk_continues_to_usage() {
    let read = read(include_str!("null_delta.sse"));
    assert_eq!(read.answer().text(), "OK");
    assert_eq!(read.answer().finish_reason, Some(FinishReason::STOP));
    assert_eq!(counts(&read), [Some(1), Some(1), Some(2), None, None]);
    // The piece of the filter has no id, no model and no time.
    assert_eq!(read.answer().messages.len(), 1);
    assert_eq!(read.answer().model.as_deref(), Some("example-model"));
    assert_eq!(read.answer().created_at, None);
}

#[test]
fn reasoning_content_streaming_surfaced_as_text_reasoning_content() {
    let events = include_str!("reasoning.sse").to_owned();
    let read = stream_with(ReasoningField("reasoning_content"), events);
    let contents = read.updates.iter().flat_map(|it| &it.contents);
    let thought = contents.filter_map(|it| it.as_reasoning()?.text.as_deref());
    assert_eq!(thought.collect::<String>(), "User asks: which is larger.");
    assert_eq!(live_text(&read), "9.8 is larger.");
    let contents = read.contents();
    let [reasoning, text] = contents.as_slice() else {
        panic!("{contents:?}")
    };
    let thought = reasoning.as_reasoning().unwrap().text.as_deref();
    assert_eq!(thought, Some("User asks: which is larger."));
    assert_eq!(text.as_text(), Some("9.8 is larger."));
}
