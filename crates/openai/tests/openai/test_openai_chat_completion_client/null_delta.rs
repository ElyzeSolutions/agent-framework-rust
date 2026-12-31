//! Pieces of an answer where `delta` is null or empty.

use agent_framework_core::types::ChatResponseUpdate;
use serde_json::{Value, json};

use crate::answers::types;
use crate::completions::{choice, update};

fn end(delta: Value, reason: &str) -> ChatResponseUpdate {
    update(choice(json!({"delta": delta, "finish_reason": reason})))
}

fn assert_only_reason(update: &ChatResponseUpdate, reason: &str) {
    assert_eq!(update.finish_reason.as_ref().unwrap().as_str(), reason);
    assert!(update.contents.is_empty(), "{:?}", update.contents);
}

#[test]
fn test_streaming_chunk_with_null_delta_is_skipped() {
    assert_only_reason(&end(Value::Null, "stop"), "stop");
}

#[test]
fn test_streaming_chunk_with_null_delta_preserves_finish_reason() {
    assert_only_reason(&end(Value::Null, "length"), "length");
}

#[test]
fn test_streaming_chunk_with_empty_delta_is_not_skipped() {
    assert_only_reason(&end(json!({}), "stop"), "stop");
}

#[test]
fn test_streaming_chunk_with_null_delta_and_usage() {
    let mut chunk = choice(json!({"delta": null, "finish_reason": "stop"}));
    chunk["usage"] = json!({"prompt_tokens": 10, "completion_tokens": 5, "total_tokens": 15});
    let update = update(chunk);
    assert_eq!(update.finish_reason.unwrap().as_str(), "stop");
    assert_eq!(types(&update.contents), ["usage"]);
}

#[test]
fn test_streaming_chunk_with_null_delta_no_tool_calls_parsed() {
    assert_only_reason(&end(Value::Null, "tool_calls"), "tool_calls");
}
