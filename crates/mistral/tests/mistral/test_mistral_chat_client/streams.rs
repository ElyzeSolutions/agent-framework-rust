use agent_framework_core::ChatOptions;
use agent_framework_core::types::{
    Arguments, ChatResponse, FinishReason, FunctionCall, JsonMap, MergeMode, UsageDetails,
};
use serde_json::{Value, json};

use crate::service::{body, call, event, stream_of, with};

#[test]
fn test_streaming_response() {
    let usage = json!({
        "prompt_tokens": 3,
        "completion_tokens": 2,
        "total_tokens": 5,
        "prompt_tokens_details": {"cached_tokens": 2},
    });
    let (updates, answer) = stream_of([
        event(json!({"content": "Hel"}), None),
        event(json!({"content": "lo"}), None),
        with(
            event(json!({"content": null}), Some("stop")),
            "usage",
            usage,
        ),
    ]);
    let texts: Vec<_> = updates.iter().map(|update| update.text().clone()).collect();
    assert_eq!(texts, ["Hel", "lo", ""]);
    let modes = updates.iter().map(|update| update.contents[0].merge_mode);
    let expected = [MergeMode::Append, MergeMode::Append, MergeMode::Replace];
    assert_eq!(modes.collect::<Vec<_>>(), expected.map(Some));

    assert_eq!(answer.text(), "Hello");
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    let usage = UsageDetails::new().with(UsageDetails::INPUT, 3);
    let usage = usage
        .with(UsageDetails::OUTPUT, 2)
        .with(UsageDetails::TOTAL, 5);
    let usage = usage.with("prompt/cached_tokens", 2);
    let usage = usage.with(UsageDetails::CACHE_READ, 2);
    assert_eq!(answer.usage_details, Some(usage));
    assert_eq!(body(ChatOptions::default()).unwrap()["stream"], true);
}

#[test]
fn test_streaming_uses_first_choice_only() {
    let mut both = event(json!({"content": "first"}), Some("stop"));
    let second = json!({"index": 1, "finish_reason": "length", "delta": {"content": "second"}});
    both["choices"].as_array_mut().unwrap().push(second);
    let answer = stream_of([both]).1;
    assert_eq!(answer.text(), "first");
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
}

#[test]
fn test_streaming_finish_reason_unmapped_is_preserved() {
    let (updates, answer) = stream_of([event(json!({"content": "partial"}), Some("error"))]);
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].finish_reason, Some("error".into()));
    assert_eq!(answer.finish_reason, Some("error".into()));
}

/// An event with pieces of calls.
fn pieces(pieces: impl IntoIterator<Item = Value>, is_last: bool) -> Value {
    let pieces: Vec<_> = pieces.into_iter().collect();
    event(
        json!({"tool_calls": pieces}),
        is_last.then_some("tool_calls"),
    )
}

fn calls(answer: &ChatResponse) -> Vec<&FunctionCall> {
    let contents = answer.messages[0].contents.iter();
    contents
        .filter_map(|content| content.as_function_call())
        .collect()
}

fn map(value: Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

/// The answer has one complete call for the weather in Paris.
fn assert_paris(answer: &ChatResponse) {
    let calls = calls(answer);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].call_id, "abc123XYZ");
    assert_eq!(calls[0].name, "get_weather");
    assert_eq!(calls[0].arguments_map(), map(json!({"location": "Paris"})));
}

fn paris(index: Option<u32>) -> Value {
    let arguments = json!(r#"{"location": "Paris"}"#);
    call("get_weather", arguments, Some("abc123XYZ"), index)
}

#[test]
fn test_streaming_tool_calls() {
    let (updates, _) = stream_of([pieces([paris(None)], true)]);
    let contents: Vec<_> = updates.iter().flat_map(|update| &update.contents).collect();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0].as_function_call().unwrap().name, "get_weather");
}

#[test]
fn test_streaming_fragmented_tool_call_coalesces() {
    let first = call("get_weather", json!(r#"{"loc"#), Some("abc123XYZ"), Some(0));
    let second = call("", json!(r#"ation": "Paris"}"#), None, Some(0));
    let answer = stream_of([pieces([first], false), pieces([second], true)]).1;
    assert_paris(&answer);
}

#[test]
fn test_streaming_interleaved_parallel_tool_calls() {
    let answer = stream_of([
        pieces(
            [call(
                "get_weather",
                json!(r#"{"loc"#),
                Some("abc123XYZ"),
                Some(0),
            )],
            false,
        ),
        pieces(
            [call(
                "get_time",
                json!(r#"{"tz"#),
                Some("def456UVW"),
                Some(1),
            )],
            false,
        ),
        pieces(
            [call("", json!(r#"ation": "Paris"}"#), None, Some(0))],
            false,
        ),
        pieces([call("", json!(r#"": "CET"}"#), None, Some(1))], true),
    ]);
    let calls = calls(&answer.1);
    let found: Vec<_> = calls
        .iter()
        .map(|call| (&*call.call_id, &*call.name, call.arguments_map()))
        .collect();
    let expected = [
        (
            "abc123XYZ",
            "get_weather",
            map(json!({"location": "Paris"})),
        ),
        ("def456UVW", "get_time", map(json!({"tz": "CET"}))),
    ];
    assert_eq!(found, expected);
}

#[test]
fn test_streaming_parallel_calls_without_indexes() {
    let both = [
        call(
            "get_weather",
            json!({"location": "Paris"}),
            Some("abc123XYZ"),
            None,
        ),
        call("get_time", json!({"tz": "CET"}), Some("def456UVW"), None),
    ];
    let answer = stream_of([pieces(both, true)]).1;
    let calls = calls(&answer);
    let ids: Vec<_> = calls.iter().map(|call| &call.call_id).collect();
    assert_eq!(ids, ["abc123XYZ", "def456UVW"]);
    let arguments = Arguments::Map(map(json!({"location": "Paris"})));
    assert_eq!(calls[0].arguments, Some(arguments));
}

#[test]
fn test_streaming_reused_index_flushes_previous_call() {
    let first = call(
        "first",
        json!(r#"{"value": 1}"#),
        Some("abc123XYZ"),
        Some(0),
    );
    let second = call(
        "second",
        json!(r#"{"value": 2}"#),
        Some("def456UVW"),
        Some(0),
    );
    let answer = stream_of([pieces([first], false), pieces([second], true)]).1;
    let names: Vec<_> = calls(&answer).iter().map(|call| &call.name).collect();
    assert_eq!(names, ["first", "second"]);
}

#[test]
fn test_streaming_tool_call_flushed_without_finish_chunk() {
    assert_paris(&stream_of([pieces([paris(Some(0))], false)]).1);
}
