//! Thinking blocks go back as they came.

use agent_framework_core::types::{Content, ErrorKind, ReasoningContent};
use serde_json::{Value, json};

use crate::answers::{around, close_block, contents, delta, full_block, open_block, stream};
use crate::requests::{assistant, blocks, one, saved, types, write};

fn thought(text: Option<&str>, signature: Option<&str>) -> Content {
    ReasoningContent {
        text: text.map(str::to_owned),
        protected_data: signature.map(str::to_owned),
        ..ReasoningContent::default()
    }
    .into()
}

fn redacted() -> Value {
    json!({"type": "redacted_thinking", "data": "synthetic-opaque-data"})
}

fn lookup() -> Value {
    json!({"type": "tool_use", "id": "toolu_test", "name": "lookup", "input": {}})
}

fn visible(signature: &str) -> Value {
    json!({"type": "thinking", "thinking": "Visible summary.", "signature": signature})
}

/// The blocks that a request has after the answer with these blocks.
fn replayed(answer: Value) -> Vec<Value> {
    blocks(assistant(contents(answer)))
}

#[test]
fn test_prepare_message_for_anthropic_text_reasoning() {
    let text = "Let me think about this...";
    let written = one(assistant(vec![thought(Some(text), None)]));
    let expected = json!([{"type": "thinking", "thinking": text}]);
    assert_eq!(written, json!({"role": "assistant", "content": expected}));
}

#[test]
fn test_prepare_message_for_anthropic_text_reasoning_with_signature() {
    let text = "Let me think about this...";
    let written = blocks(assistant(vec![thought(Some(text), Some("sig_abc123"))]));
    let expected = json!({"type": "thinking", "thinking": text, "signature": "sig_abc123"});
    assert_eq!(written, [expected]);
}

#[test]
fn test_prepare_message_for_anthropic_unsigned_native_thinking_is_thinking() {
    let expected = json!({"type": "thinking", "thinking": "Visible summary."});
    assert_eq!(replayed(json!([visible("")])), [expected]);
}

#[test]
fn test_prepare_message_for_anthropic_provider_reasoning_without_signature_is_text() {
    let summary = ReasoningContent {
        id: Some("rs_abc123".into()),
        text: Some("Foundry summary".into()),
        ..ReasoningContent::default()
    };
    let written = blocks(assistant(vec![summary.into()]));
    assert_eq!(
        written,
        [json!({"type": "text", "text": "Foundry summary"})]
    );
}

#[test]
fn test_prepare_message_for_anthropic_attaches_signature_only_reasoning() {
    let text = "Let me think about this...";
    let message = assistant(vec![
        thought(Some(text), None),
        thought(None, Some("sig_abc123")),
    ]);
    let expected = json!({"type": "thinking", "thinking": text, "signature": "sig_abc123"});
    assert_eq!(blocks(message), [expected]);
}

#[test]
fn test_prepare_message_for_anthropic_empty_signed_thinking_is_replayed() {
    let call = Content::function_call("toolu_test", "lookup", "{}");
    let message = assistant(vec![thought(Some(""), Some("synthetic-signature")), call]);
    let expected = json!({"type": "thinking", "thinking": "", "signature": "synthetic-signature"});
    assert_eq!(blocks(message), [expected, lookup()]);
}

#[test]
fn test_prepare_message_for_anthropic_redacted_thinking_with_tool_use() {
    assert_eq!(
        replayed(json!([redacted(), lookup()])),
        [redacted(), lookup()]
    );
}

#[test]
fn test_parse_then_replay_anthropic_redacted_thinking_preserves_payload() {
    let message = assistant(contents(json!([redacted(), lookup()])));
    assert_eq!(blocks(saved(&message)), [redacted(), lookup()]);
}

#[test]
fn test_prepare_message_for_anthropic_thinking_then_redacted_thinking_with_tool_use() {
    let answer = [visible("synthetic-signature"), redacted(), lookup()];
    assert_eq!(replayed(json!(answer)), answer);
}

#[test]
fn test_prepare_message_for_anthropic_redacted_thinking_without_payload_raises() {
    let empty = ReasoningContent {
        id: Some("reasoning-test".into()),
        ..ReasoningContent::default()
    };
    let empty = Content::from(empty)
        .with_property("anthropic", json!({"reasoning_block": "redacted_thinking"}));
    let call = Content::function_call("toolu_test", "lookup", "{}");
    let error = write(&[assistant(vec![empty, call])]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Content);
    assert!(error.to_string().contains("redacted thinking"), "{error}");
}

#[test]
fn test_streaming_replay_preserves_redacted_thinking_block() {
    let signature = json!({"type": "signature_delta", "signature": "synthetic-signature"});
    let mut events = vec![
        open_block(0, visible("")),
        delta(0, signature),
        close_block(0),
    ];
    events.extend(full_block(1, redacted()));
    events.extend(full_block(2, lookup()));
    let contents = stream(&around(&events, "tool_use")).contents();
    let thoughts = contents.iter().filter(|it| it.as_reasoning().is_some());
    assert_eq!(thoughts.count(), 2);
    let expected = [visible("synthetic-signature"), redacted(), lookup()];
    assert_eq!(blocks(assistant(contents)), expected);
}

#[test]
fn test_streaming_replay_preserves_only_redacted_thinking_block() {
    let events = [full_block(0, redacted()), full_block(1, lookup())].concat();
    let contents = stream(&around(&events, "tool_use")).contents();
    assert_eq!(blocks(assistant(contents)), [redacted(), lookup()]);
}

#[test]
fn test_streaming_replay_preserves_empty_signed_thinking_block() {
    let empty = json!({"type": "thinking", "thinking": "", "signature": ""});
    let signature = json!({"type": "signature_delta", "signature": "synthetic-signature"});
    let mut events = vec![open_block(0, empty), delta(0, signature), close_block(0)];
    events.extend(full_block(1, lookup()));
    let contents = stream(&around(&events, "tool_use")).contents();
    let thought = contents[0].as_reasoning().unwrap();
    assert_eq!(thought.text.as_deref(), Some(""));
    assert_eq!(
        thought.protected_data.as_deref(),
        Some("synthetic-signature")
    );
    let written = blocks(assistant(contents));
    let expected = json!({"type": "thinking", "thinking": "", "signature": "synthetic-signature"});
    assert_eq!(written[0], expected);
    assert_eq!(types(&written), ["thinking", "tool_use"]);
}

#[test]
fn test_prepare_message_for_anthropic_skips_orphan_signature_only_reasoning() {
    let call = Content::function_call("call_123", "get_weather", r#"{"location":"San Francisco"}"#);
    let written = blocks(assistant(vec![thought(None, Some("sig_abc123")), call]));
    assert_eq!(types(&written), ["tool_use"]);
    assert_eq!(written[0]["id"], "call_123");
}
