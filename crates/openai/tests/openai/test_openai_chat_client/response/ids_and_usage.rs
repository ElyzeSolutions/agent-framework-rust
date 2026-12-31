//! The ids of an answer, its time, and the count of its tokens.

use agent_framework_core::types::{ContentKind, Role, UsageDetails};
use agent_framework_openai::response::RawJson;
use serde_json::{Value, json};

use crate::answers::{Read, body, context, only, read, read_stream, update, with};

#[test]
fn test_parse_response_with_store_false() {
    let mut context = context();
    context.store = Some(false);
    let body = with(json!({"id": "resp_123", "conversation": {"id": "conv_456"}}));
    assert_eq!(read(&body, &context).unwrap().conversation_id, None);
}

#[test]
fn test_parse_response_uses_response_id_when_no_conversation() {
    let mut context = context();
    context.store = Some(true);
    let body = with(json!({"id": "resp_789", "conversation": null}));
    let answer = read(&body, &context).unwrap();
    assert_eq!(answer.conversation_id.as_deref(), Some("resp_789"));
}

fn check_ids(kind: &str) {
    let update = update(json!({
        "type": kind,
        "response": {"id": "resp_1234", "conversation": {"id": "conv_5678"}},
    }));
    assert_eq!(update.response_id.as_deref(), Some("resp_1234"));
    assert_eq!(update.conversation_id.as_deref(), Some("conv_5678"));
}

#[test]
fn test_streaming_response_created_type() {
    check_ids("response.created");
}

#[test]
fn test_streaming_response_in_progress_type() {
    check_ids("response.in_progress");
}

#[test]
fn test_streaming_response_basic_structure() {
    let event = json!({"type": "response.something_new", "field": 1});
    let update = update(event.clone());
    assert_eq!(update.role, Some(Role::ASSISTANT));
    assert_eq!(update.model.as_deref(), Some("test-model"));
    assert_eq!(update.contents, []);
    let raw: Value = update.raw.get::<RawJson>().unwrap().read().unwrap();
    assert_eq!(raw, event);
}

#[test]
fn test_responses_client_created_at_uses_utc() {
    let body = with(json!({"created_at": 1_733_011_890}));
    let answer = read(&body, &context()).unwrap();
    assert_eq!(
        answer.created_at.as_deref(),
        Some("2024-12-01T00:11:30.000000Z")
    );
}

/// Reads a stream with this answer in its last event.
fn completed(fields: Value) -> Read {
    let event = json!({"type": "response.completed", "response": with(fields)});
    read_stream(body(&[event]), context())
}

#[test]
fn test_streaming_response_completed_sets_created_at() {
    let read = completed(json!({"created_at": 1_000_000_000.0}));
    assert_eq!(
        read.updates[0].created_at.as_deref(),
        Some("2001-09-09T01:46:40.000000Z")
    );
}

#[test]
fn test_streaming_chunk_with_usage_only() {
    let read = completed(json!({"usage": {
        "input_tokens": 50,
        "output_tokens": 25,
        "total_tokens": 75,
        "input_tokens_details": null,
        "output_tokens_details": null,
    }}));
    let content = only(&read.updates[0].contents);
    let ContentKind::Usage(usage) = &content.kind else {
        panic!("{content:?}")
    };
    assert_eq!(usage.usage_details.get(UsageDetails::TOTAL), Some(75));
}

/// The counts of a whole answer. The counts of a stream are the same.
fn usage(input: i64, output: i64, input_details: Value, output_details: Value) -> UsageDetails {
    let fields = json!({"usage": {
        "input_tokens": input,
        "output_tokens": output,
        "total_tokens": input + output,
        "input_tokens_details": input_details,
        "output_tokens_details": output_details,
    }});
    let whole = read(&with(fields.clone()), &context()).unwrap();
    let streamed = completed(fields);
    assert_eq!(whole.usage_details, streamed.answer().usage_details);
    whole.usage_details.unwrap()
}

#[test]
fn test_usage_details_basic() {
    let details = usage(100, 50, json!(null), json!(null));
    let expected = UsageDetails::new()
        .with(UsageDetails::INPUT, 100)
        .with(UsageDetails::OUTPUT, 50)
        .with(UsageDetails::TOTAL, 150);
    assert_eq!(details, expected);
}

#[test]
fn test_usage_details_with_cached_tokens() {
    let cached = json!({"cached_tokens": 25, "cache_write_tokens": null});
    let details = usage(200, 75, cached, json!(null));
    assert_eq!(details.get("input_token_count"), Some(200));
    assert_eq!(details.get("openai.cached_input_tokens"), Some(25));
    assert_eq!(details.get("cache_read_input_token_count"), Some(25));
}

#[test]
fn test_usage_details_with_cache_write_tokens() {
    let cached = json!({"cached_tokens": 0, "cache_write_tokens": 1024});
    let details = usage(2000, 60, cached, json!(null));
    assert_eq!(details.get("openai.cache_write_tokens"), Some(1024));
    assert_eq!(details.get("cache_creation_input_token_count"), Some(1024));
    assert_eq!(details.get("cache_read_input_token_count"), Some(0));
}

#[test]
fn test_usage_details_omits_missing_cache_write_tokens() {
    let details = usage(100, 20, json!({"cached_tokens": 10}), json!(null));
    assert!(!details.contains("openai.cache_write_tokens"));
    assert!(!details.contains("cache_creation_input_token_count"));
    assert_eq!(details.get("cache_read_input_token_count"), Some(10));
}

#[test]
fn test_usage_details_with_reasoning_tokens() {
    let details = usage(150, 80, json!(null), json!({"reasoning_tokens": 30}));
    assert_eq!(details.get("output_token_count"), Some(80));
    assert_eq!(details.get("openai.reasoning_tokens"), Some(30));
    assert_eq!(details.get("reasoning_output_token_count"), Some(30));
}

/// All names of the counts that only some answers have.
const MORE: [&str; 6] = [
    "openai.cache_write_tokens",
    "cache_creation_input_token_count",
    "openai.cached_input_tokens",
    "cache_read_input_token_count",
    "openai.reasoning_tokens",
    "reasoning_output_token_count",
];

#[test]
fn test_usage_details_with_zero_cached_and_reasoning_tokens() {
    let cached = json!({"cached_tokens": 0, "cache_write_tokens": 0});
    let details = usage(150, 80, cached, json!({"reasoning_tokens": 0}));
    for name in MORE {
        assert_eq!(details.get(name), Some(0), "{name}");
    }
}

#[test]
fn test_usage_details_omits_missing_cached_and_reasoning_tokens() {
    let cached = json!({"cached_tokens": null, "cache_write_tokens": null});
    let details = usage(150, 80, cached, json!({"reasoning_tokens": null}));
    for name in MORE {
        assert!(!details.contains(name), "{name}");
    }
}
