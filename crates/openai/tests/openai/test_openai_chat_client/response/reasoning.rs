//! What the model thinks: the text, its summary, and the signature of the service.

use agent_framework_core::types::{Content, MergeMode, ReasoningContent, Role};
use agent_framework_openai::response::RawJson;
use serde_json::{Value, json};

use crate::answers::{
    added, contents, delta, done, only, stream, types, update, whole, whole_part,
};

fn reasoning(content: &Content) -> &ReasoningContent {
    content.as_reasoning().unwrap()
}

#[test]
fn test_streamed_encrypted_reasoning_without_visible_text_is_replayable() {
    let item = json!({
        "type": "reasoning",
        "id": "rs_encrypted_only",
        "encrypted_content": "encrypted-only",
    });
    let contents = stream(&[done(&item)]).contents();
    let expected = ReasoningContent {
        id: Some("rs_encrypted_only".into()),
        text: Some(String::new()),
        protected_data: Some("encrypted-only".into()),
        status: None,
    };
    assert_eq!(reasoning(only(&contents)), &expected);
}

#[test]
fn test_response_content_creation_with_reasoning() {
    let contents = contents(json!([{
        "type": "reasoning",
        "content": [{"type": "reasoning_text", "text": "Reasoning step"}],
        "summary": [{"type": "summary_text", "text": "Summary"}],
    }]));
    assert_eq!(contents.len(), 2);
    assert_eq!(
        reasoning(&contents[0]).text.as_deref(),
        Some("Reasoning step")
    );
}

#[test]
fn test_response_content_keeps_reasoning_and_function_calls_in_one_message() {
    let call = |number: u32, arguments: &str| {
        json!({
            "type": "function_call",
            "id": format!("fc_{number}"),
            "call_id": format!("call_{number}"),
            "name": format!("tool_{number}"),
            "arguments": arguments,
        })
    };
    let answer = whole(json!([
        {
            "type": "reasoning",
            "id": "rs_123",
            "content": [{"type": "reasoning_text", "text": "Reasoning step"}],
            "summary": [],
        },
        call(1, r#"{"x": 1}"#),
        call(2, r#"{"y": 2}"#),
    ]));
    assert_eq!(answer.messages.len(), 1);
    assert_eq!(answer.messages[0].role, Role::ASSISTANT);
    assert_eq!(
        types(&answer.messages[0].contents),
        ["text_reasoning", "function_call", "function_call"]
    );
}

#[test]
fn test_parse_chunk_from_openai_reasoning() {
    let update = update(added(&json!({
        "type": "reasoning",
        "content": [{"text": "Analyzing the problem step by step..."}],
        "summary": ["Problem analysis summary"],
    })));
    let content = only(&update.contents);
    assert_eq!(
        reasoning(content).text.as_deref(),
        Some("Analyzing the problem step by step...")
    );
    assert_eq!(
        content.additional_properties["summary"],
        "Problem analysis summary"
    );
}

/// The event itself is on the update, one time.
fn check_event(event: Value, id: &str, text: &str) {
    let update = update(event.clone());
    let content = reasoning(only(&update.contents));
    assert_eq!(content.id.as_deref(), Some(id));
    assert_eq!(content.text.as_deref(), Some(text));
    let raw: Value = update.raw.get::<RawJson>().unwrap().read().unwrap();
    assert_eq!(raw, event);
    assert_eq!(update.additional_properties, None);
}

#[test]
fn test_streaming_reasoning_text_delta_event() {
    let event = delta("reasoning_text", "reasoning_123", "reasoning delta");
    check_event(event, "reasoning_123", "reasoning delta");
}

#[test]
fn test_streaming_reasoning_summary_text_delta_event() {
    let event = delta("reasoning_summary_text", "summary_789", "summary delta");
    check_event(event, "summary_789", "summary delta");
}

/// The end of a text has the whole text. `events` are the events before it.
fn check_done(events: &[Value], kind: &str, id: &str, text: &str) {
    let mut event = whole_part(kind, id, "text", text);
    event["logprobs"] = json!([{"token": "complete"}]);
    let mut events = events.to_vec();
    events.push(event);
    let read = stream(&events);

    let update = read.updates.last().unwrap();
    let content = only(&update.contents);
    assert_eq!(reasoning(content).id.as_deref(), Some(id));
    assert_eq!(reasoning(content).text.as_deref(), Some(text));
    assert_eq!(content.merge_mode, Some(MergeMode::Replace));
    let props = update.additional_properties.clone().unwrap();
    assert_eq!(
        Value::Object(props),
        json!({"logprobs": [{"token": "complete"}]})
    );
    let contents = read.contents();
    assert_eq!(reasoning(only(&contents)).text.as_deref(), Some(text));
}

#[test]
fn test_streaming_reasoning_text_done_event_replaces_prior_deltas() {
    let before = [delta("reasoning_text", "reasoning_456", "complete")];
    check_done(
        &before,
        "reasoning_text",
        "reasoning_456",
        "complete reasoning",
    );
}

#[test]
fn test_streaming_reasoning_text_done_event_fallback_without_deltas() {
    check_done(&[], "reasoning_text", "reasoning_456", "complete reasoning");
}

#[test]
fn test_streaming_reasoning_summary_text_done_event_replaces_prior_deltas() {
    let before = [delta("reasoning_summary_text", "summary_012", "complete")];
    check_done(
        &before,
        "reasoning_summary_text",
        "summary_012",
        "complete summary",
    );
}

#[test]
fn test_streaming_reasoning_summary_text_done_event_fallback_without_deltas() {
    check_done(
        &[],
        "reasoning_summary_text",
        "summary_012",
        "complete summary",
    );
}

#[test]
fn test_streaming_reasoning_deltas_then_done_no_duplication() {
    let read = stream(&[
        delta("reasoning_text", "reasoning_seq", "Hello "),
        delta("reasoning_text", "reasoning_seq", "world"),
        whole_part("reasoning_text", "reasoning_seq", "text", "Hello world"),
    ]);
    let contents = read.updates.iter().flat_map(|update| &update.contents);
    let modes: Vec<_> = contents
        .map(|content| content.merge_mode.unwrap())
        .collect();
    assert_eq!(
        modes,
        [MergeMode::Append, MergeMode::Append, MergeMode::Replace]
    );
    let contents = read.contents();
    let content = only(&contents);
    assert_eq!(reasoning(content).text.as_deref(), Some("Hello world"));
    assert_eq!(content.merge_mode, None);
}

#[test]
fn test_inner_get_response_streaming_create_uses_done_snapshot() {
    let read = stream(&[
        delta("reasoning_text", "reasoning_create", "Hello "),
        whole_part("reasoning_text", "reasoning_create", "text", "Hello "),
    ]);
    let contents = read.updates.iter().flat_map(|update| &update.contents);
    let pieces: Vec<_> = contents
        .map(|content| reasoning(content).text.as_deref().unwrap())
        .collect();
    assert_eq!(pieces, ["Hello ", "Hello "]);
    let contents = read.contents();
    assert_eq!(reasoning(only(&contents)).text.as_deref(), Some("Hello "));
}

#[test]
fn test_streaming_reasoning_events_preserve_metadata() {
    for (kind, name) in [
        ("output_text", "text"),
        ("reasoning_text", "text_reasoning"),
    ] {
        let mut event = delta(kind, "item", "some letters");
        event["logprobs"] = json!([{"token": "some"}]);
        let update = update(event);
        let props = update.additional_properties.unwrap();
        assert_eq!(
            Value::Object(props),
            json!({"logprobs": [{"token": "some"}]})
        );
        assert_eq!(types(&update.contents), [name]);
    }
}
