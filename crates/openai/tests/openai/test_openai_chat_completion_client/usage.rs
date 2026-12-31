//! Token counts.

use serde_json::{Value, json};

use crate::answers::types;
use crate::completions::{chunk, completion, read, update};

/// The counts of an answer, with the names of the framework.
fn counts(usage: Value) -> Value {
    let mut body = completion(json!({"role": "assistant", "content": "hi"}));
    body["usage"] = usage;
    let usage = read(&body).unwrap().usage_details.unwrap();
    serde_json::to_value(usage).unwrap()
}

#[test]
fn test_usage_content_in_streaming_response() {
    let update = update(chunk(json!({
        "usage": {"prompt_tokens": 100, "completion_tokens": 50, "total_tokens": 150},
    })));
    assert_eq!(types(&update.contents), ["usage"]);
    let usage = serde_json::to_value(update.contents[0].as_usage()).unwrap();
    assert_eq!(usage["input_token_count"], 100);
    assert_eq!(usage["output_token_count"], 50);
    assert_eq!(usage["total_token_count"], 150);
}

#[test]
fn test_parse_usage_preserves_zero_valued_optional_token_details() {
    let counts = counts(json!({
        "prompt_tokens": 100,
        "completion_tokens": 50,
        "total_tokens": 150,
        "completion_tokens_details": {
            "accepted_prediction_tokens": 0,
            "audio_tokens": 0,
            "reasoning_tokens": 0,
            "rejected_prediction_tokens": 0,
        },
        "prompt_tokens_details": {"audio_tokens": 0, "cached_tokens": 0},
    }));
    for name in [
        "completion/accepted_prediction_tokens",
        "completion/audio_tokens",
        "completion/reasoning_tokens",
        "reasoning_output_token_count",
        "completion/rejected_prediction_tokens",
        "prompt/audio_tokens",
        "prompt/cached_tokens",
        "cache_read_input_token_count",
    ] {
        assert_eq!(counts[name], 0, "{name}");
    }
}

#[test]
fn test_parse_usage_with_cache_write_tokens() {
    let counts = counts(json!({
        "prompt_tokens": 2000,
        "completion_tokens": 60,
        "total_tokens": 2060,
        "completion_tokens_details": null,
        "prompt_tokens_details": {
            "audio_tokens": null,
            "cached_tokens": 0,
            "cache_write_tokens": 1024,
        },
    }));
    assert_eq!(counts["prompt/cache_write_tokens"], 1024);
    assert_eq!(counts["cache_creation_input_token_count"], 1024);
    assert_eq!(counts["cache_read_input_token_count"], 0);
}

#[test]
fn test_parse_usage_omits_missing_cache_write_tokens() {
    let counts = counts(json!({
        "prompt_tokens": 100,
        "completion_tokens": 20,
        "total_tokens": 120,
        "completion_tokens_details": null,
        "prompt_tokens_details": {"audio_tokens": null, "cached_tokens": 10},
    }));
    assert!(counts.get("prompt/cache_write_tokens").is_none());
    assert!(counts.get("cache_creation_input_token_count").is_none());
    assert_eq!(counts["cache_read_input_token_count"], 10);
}

#[test]
fn test_streaming_chunk_with_usage_and_text() {
    let update = update(chunk(json!({
        "choices": [{"index": 0, "delta": {"content": "Hello world", "role": "assistant"}}],
        "usage": {"prompt_tokens": 18, "completion_tokens": 5, "total_tokens": 23},
    })));
    assert_eq!(types(&update.contents), ["usage", "text"]);
    assert_eq!(update.text(), "Hello world");
}
