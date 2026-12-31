//! Texts and their citations, and contents that the service does not take.

use agent_framework_core::types::{Annotation, Content, ErrorContent, Role, UsageDetails};
use serde_json::{Value, json};

use crate::requests::{NOTHING, assistant, part, stateless, user};

fn error() -> Content {
    let error = ErrorContent {
        message: Some("Operation failed".into()),
        error_code: Some("ERR_123".into()),
        error_details: Some("Invalid parameter".into()),
    };
    error.into()
}

fn usage() -> Content {
    let usage = UsageDetails::new();
    let usage = usage
        .with("input_token_count", 100)
        .with("output_token_count", 50)
        .with("total_token_count", 150);
    Content::usage(usage)
}

/// The annotations of an assistant text.
fn annotations(notes: Vec<Annotation>) -> Value {
    let text = Content::text("Per the docs, the answer is X. See also the report.");
    let text = notes.into_iter().fold(text, Content::with_annotation);
    let sent = part(Role::ASSISTANT, text).unwrap();
    assert_eq!(sent["type"], "output_text");
    sent["annotations"].clone()
}

fn span(start: u64, end: u64) -> Value {
    json!({"type": "text_span", "start_index": start, "end_index": end})
}

fn report(regions: Value) -> Annotation {
    Annotation::citation()
        .with("title", "Report")
        .with("url", "https://example.com/report")
        .with("annotated_regions", regions)
}

fn report_at(start: u64, end: u64) -> Value {
    json!({
        "type": "url_citation",
        "url": "https://example.com/report",
        "title": "Report",
        "start_index": start,
        "end_index": end,
    })
}

#[test]
fn test_prepare_marked_refusal_text_uses_native_assistant_shape_and_input_text_fallback() {
    let text = "I cannot help with that.";
    let refusal = || Content::text(text).with_property("model_output_kind", "refusal");
    assert_eq!(
        json!(stateless(&[assistant(vec![refusal()])])),
        json!([{
            "type": "message",
            "role": "assistant",
            "content": [{"type": "refusal", "refusal": text}],
        }])
    );
    assert_eq!(
        json!(stateless(&[user(vec![refusal()])])),
        json!([{
            "type": "message",
            "role": "user",
            "content": [{"type": "input_text", "text": text}],
        }])
    );
}

#[test]
fn test_prepare_content_for_openai_error_content() {
    assert_eq!(part(Role::ASSISTANT, error()), None);
}

#[test]
fn test_prepare_content_for_openai_usage_content() {
    assert_eq!(part(Role::ASSISTANT, usage()), None);
}

#[test]
fn test_prepare_content_for_openai_hosted_vector_store_content() {
    let store = Content::hosted_vector_store("vs_123");
    assert_eq!(part(Role::ASSISTANT, store), None);
}

#[test]
fn test_prepare_content_for_openai_text_uses_role_specific_type() {
    assert_eq!(
        part(Role::USER, Content::text("hello")).unwrap(),
        json!({"type": "input_text", "text": "hello"})
    );
    // Without `logprobs`, because the service gave none.
    assert_eq!(
        part(Role::ASSISTANT, Content::text("hello")).unwrap(),
        json!({"type": "output_text", "text": "hello", "annotations": []})
    );
}

#[test]
fn test_prepare_content_for_openai_replays_real_assistant_logprobs() {
    let logprobs = json!([{
        "token": "hello",
        "bytes": [104, 101, 108, 108, 111],
        "logprob": -0.1,
        "top_logprobs": [],
    }]);
    let text = Content::text("hello").with_property("logprobs", logprobs.clone());
    assert_eq!(part(Role::ASSISTANT, text).unwrap()["logprobs"], logprobs);
}

#[test]
fn test_prepare_messages_for_openai_assistant_history_uses_output_text_with_annotations() {
    let input = stateless(&[
        user(vec!["What is async/await?".into()]),
        assistant(vec!["Async/await enables non-blocking concurrency.".into()]),
    ]);
    assert_eq!(input[0]["role"], "user");
    assert_eq!(input[0]["content"][0]["type"], "input_text");
    assert_eq!(input[1]["role"], "assistant");
    assert_eq!(input[1]["content"][0]["type"], "output_text");
    assert_eq!(input[1]["content"][0]["annotations"], json!([]));
}

#[test]
fn test_prepare_message_for_openai_filters_error_content() {
    assert_eq!(stateless(&[assistant(vec![error()])]), NOTHING);
}

#[test]
fn test_chat_message_with_usage_content() {
    assert_eq!(stateless(&[assistant(vec![usage()])]), NOTHING);
}

#[test]
fn test_assistant_text_preserves_citation_annotations_on_roundtrip() {
    let notes = annotations(vec![
        Annotation::citation()
            .with("file_id", "file-abc123")
            .with("url", "guidelines.md")
            .with("additional_properties", json!({"index": 12})),
        report(json!([span(40, 46)])),
        Annotation::citation()
            .with("file_id", "file-container456")
            .with("url", "data.csv")
            .with(
                "additional_properties",
                json!({"container_id": "container-789"}),
            )
            .with("annotated_regions", json!([span(0, 3)])),
    ]);
    assert_eq!(
        notes,
        json!([
            {
                "type": "file_citation",
                "file_id": "file-abc123",
                "filename": "guidelines.md",
                "index": 12,
            },
            report_at(40, 46),
            {
                "type": "container_file_citation",
                "file_id": "file-container456",
                "container_id": "container-789",
                "filename": "data.csv",
                "start_index": 0,
                "end_index": 3,
            },
        ])
    );
}

#[test]
fn test_assistant_text_preserves_file_path_annotation() {
    let note = Annotation::citation()
        .with("file_id", "file-only")
        .with("additional_properties", json!({"index": 42}));
    let expected = json!([{"type": "file_path", "file_id": "file-only", "index": 42}]);
    assert_eq!(annotations(vec![note]), expected);
}

#[test]
fn test_assistant_text_fans_out_multiple_annotated_regions() {
    let note = report(json!([span(4, 10), span(16, 22), span(36, 42)]));
    let expected = json!([report_at(4, 10), report_at(16, 22), report_at(36, 42)]);
    assert_eq!(annotations(vec![note]), expected);
}

#[test]
fn test_assistant_text_does_not_emit_source_coordinate_regions_as_output_spans() {
    let note = report(json!([span(40, 46)]));
    let note = note.with("annotated_regions_coordinate_space", "source");
    assert_eq!(annotations(vec![note]), json!([]));
}

#[test]
fn test_assistant_text_skips_regions_with_invalid_span() {
    let note = report(json!([{"type": "text_span"}, span(4, 10)]));
    assert_eq!(annotations(vec![note]), json!([report_at(4, 10)]));
}

#[test]
fn test_assistant_text_without_annotations_emits_empty_list() {
    let sent = part(Role::ASSISTANT, Content::text("hello")).unwrap();
    assert_eq!(sent["type"], "output_text");
    assert_eq!(sent["text"], "hello");
    assert_eq!(sent["annotations"], json!([]));
}
