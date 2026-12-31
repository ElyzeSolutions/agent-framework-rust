//! The tokens of an answer.

use agent_framework_anthropic::response::AnswerContext;
use agent_framework_core::types::{MergeMode, UsageDetails};
use serde_json::{Value, json};

use crate::answers::{Read, delta_of_message, read, start, stream};
use crate::requests::message;

const INPUT: &str = "input_token_count";
const OUTPUT: &str = "output_token_count";
const WRITTEN: &str = "cache_creation_input_token_count";
const CACHED: &str = "cache_read_input_token_count";

fn whole(usage: Value) -> Option<UsageDetails> {
    let mut answer = message(json!([]), "end_turn");
    answer["usage"] = usage;
    read(&answer, &AnswerContext::default())
        .unwrap()
        .usage_details
}

#[test]
fn test_parse_usage_from_anthropic_basic() {
    let usage = whole(json!({"input_tokens": 10, "output_tokens": 5})).unwrap();
    assert_eq!((usage.get(INPUT), usage.get(OUTPUT)), (Some(10), Some(5)));
}

#[test]
fn test_parse_usage_from_anthropic_none() {
    assert_eq!(whole(Value::Null), None);
}

#[test]
fn test_parse_usage_with_cache_tokens() {
    let usage = whole(json!({
        "input_tokens": 100, "output_tokens": 50, "cache_creation_input_tokens": 20,
        "cache_read_input_tokens": 30,
    }));
    let usage = usage.unwrap();
    for (name, count) in [
        (OUTPUT, 50),
        (INPUT, 150),
        ("anthropic.cache_creation_input_tokens", 20),
        ("anthropic.cache_read_input_tokens", 30),
        (WRITTEN, 20),
        (CACHED, 30),
    ] {
        assert_eq!(usage.get(name), Some(count), "{name}");
    }
}

#[test]
fn test_parse_usage_preserves_zero_cache_tokens() {
    let usage = whole(json!({
        "input_tokens": 100, "output_tokens": 50, "cache_creation_input_tokens": 0,
        "cache_read_input_tokens": 0,
    }));
    let usage = usage.unwrap();
    for name in [
        "anthropic.cache_creation_input_tokens",
        "anthropic.cache_read_input_tokens",
        WRITTEN,
        CACHED,
    ] {
        assert_eq!(usage.get(name), Some(0), "{name}");
    }
}

/// An answer that says its tokens at the start and at the end.
fn streamed(first: Value, last: Value) -> (Read, UsageDetails) {
    let mut begin = start("msg_usage");
    begin["message"]["usage"] = first;
    let mut end = delta_of_message("end_turn");
    end["usage"] = last;
    let read = stream(&[begin, end, json!({"type": "message_stop"})]);
    let usage = read.answer().usage_details.clone().unwrap();
    (read, usage)
}

#[test]
fn test_streaming_usage_not_double_counted() {
    let (read, usage) = streamed(
        json!({"input_tokens": 10, "output_tokens": 1}),
        json!({"output_tokens": 25}),
    );
    let contents = read.updates.iter().flat_map(|update| &update.contents);
    assert_eq!(contents.clone().count(), 2);
    assert!(
        contents
            .clone()
            .all(|it| it.merge_mode == Some(MergeMode::Append))
    );
    assert_eq!((usage.get(INPUT), usage.get(OUTPUT)), (Some(10), Some(25)));
}

#[test]
fn test_streaming_usage_delta_input_not_double_counted() {
    let (_, usage) = streamed(
        json!({"input_tokens": 10, "output_tokens": 1}),
        json!({"input_tokens": 12, "output_tokens": 25}),
    );
    assert_eq!((usage.get(INPUT), usage.get(OUTPUT)), (Some(12), Some(25)));
}

#[test]
fn test_streaming_usage_preserves_cache_tokens_across_delta() {
    let (_, usage) = streamed(
        json!({
            "input_tokens": 100, "output_tokens": 1, "cache_creation_input_tokens": 20,
            "cache_read_input_tokens": 30,
        }),
        json!({"input_tokens": 120, "output_tokens": 25, "cache_read_input_tokens": null}),
    );
    assert_eq!((usage.get(INPUT), usage.get(OUTPUT)), (Some(170), Some(25)));
    assert_eq!(
        (usage.get(WRITTEN), usage.get(CACHED)),
        (Some(20), Some(30))
    );
}
