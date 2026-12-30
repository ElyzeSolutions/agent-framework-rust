//! Reasoning that becomes one part, and reasoning that must stay apart.

use agent_framework_types::{
    AgentResponse, AgentResponseUpdate, Content, ErrorKind, ReasoningContent,
};
use serde_json::json;

use super::{add, reasoning, replacing, texts, with_properties};

fn body(content: &Content) -> &ReasoningContent {
    content.as_reasoning().unwrap()
}

/// The contents of the only message after a stream of these contents.
fn joined(contents: Vec<Content>) -> Vec<Content> {
    let updates = contents
        .into_iter()
        .map(|content| AgentResponseUpdate::new(vec![content]));
    let mut response = AgentResponse::from_updates(updates).unwrap();
    assert_eq!(response.messages.len(), 1);
    response.messages.remove(0).contents
}

#[test]
fn test_text_reasoning_content_add_coverage() {
    let sum = add(
        &Content::reasoning("Thinking 1"),
        &Content::reasoning(" Thinking 2"),
    );
    assert_eq!(body(&sum).text.as_deref(), Some("Thinking 1 Thinking 2"));
}

#[test]
fn test_text_reasoning_replace_resets_semantic_payload() {
    let with_status = |text: &str, data: &str, status: &str| -> Content {
        ReasoningContent {
            id: None,
            text: Some(text.to_owned()),
            protected_data: Some(data.to_owned()),
            status: Some(status.to_owned()),
        }
        .into()
    };
    let first = with_status("delta", "old", "in_progress");
    let snapshot = with_status("snapshot", "new", "completed");
    assert_eq!(
        body(&add(&first, &replacing(snapshot.clone()))),
        body(&snapshot)
    );
}

#[test]
fn test_text_reasoning_content_iadd_coverage() {
    let mut first = Content::reasoning("Thinking 1");
    first.join(Content::reasoning(" Thinking 2")).unwrap();
    assert_eq!(body(&first).text.as_deref(), Some("Thinking 1 Thinking 2"));
}

#[test]
fn test_text_reasoning_content_add_preserves_id() {
    let first = reasoning(Some("rs_abc123"), Some("Thinking part 1"), None);
    let sum = add(&first, &reasoning(Some("rs_abc123"), Some(" part 2"), None));
    assert_eq!(
        sum,
        reasoning(Some("rs_abc123"), Some("Thinking part 1 part 2"), None)
    );
}

#[test]
fn test_text_reasoning_content_add_id_fallback_to_other() {
    let first = reasoning(None, Some("Thinking part 1"), None);
    let sum = add(&first, &reasoning(Some("rs_abc123"), Some(" part 2"), None));
    assert_eq!(body(&sum).id.as_deref(), Some("rs_abc123"));
}

#[test]
fn test_text_reasoning_content_add_preserves_id_with_encrypted_content() {
    let first = reasoning(Some("rs_abc123"), Some("Thinking"), None)
        .with_property("encrypted_content", "enc_blob_data");
    let sum = add(&first, &reasoning(Some("rs_abc123"), Some(" more"), None));
    assert_eq!(body(&sum).text.as_deref(), Some("Thinking more"));
    assert_eq!(body(&sum).id.as_deref(), Some("rs_abc123"));
    assert_eq!(
        sum.additional_properties["encrypted_content"],
        "enc_blob_data"
    );
}

#[test]
fn test_text_reasoning_content_add_conflicting_ids_raises() {
    let mut first = reasoning(Some("rs_abc123"), Some("Thinking part 1"), None);
    let before = first.clone();
    let error = first
        .join(reasoning(Some("rs_xyz789"), Some(" part 2"), None))
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::AdditionMismatch);
    assert!(error.message().contains("different ids"), "{error}");
    assert_eq!(first, before);
}

#[test]
fn test_text_reasoning_content_add_preserves_empty_text_with_signature() {
    let signature = reasoning(None, None, Some("synthetic-signature"));
    let sum = add(&reasoning(None, Some(""), None), &signature);
    assert_eq!(sum, reasoning(None, Some(""), Some("synthetic-signature")));

    let sum = add(&reasoning(None, None, None), &signature);
    assert_eq!(sum, signature);
}

#[test]
fn test_text_reasoning_content_add_neither_has_id() {
    let sum = add(
        &Content::reasoning("Thinking part 1"),
        &Content::reasoning(" part 2"),
    );
    assert_eq!(sum, reasoning(None, Some("Thinking part 1 part 2"), None));
}

#[test]
fn test_coalesce_text_reasoning_with_different_ids() {
    let contents = joined(vec![
        reasoning(Some("rs_aaa"), Some("Thinking A1"), None),
        reasoning(Some("rs_aaa"), Some(" A2"), None),
        reasoning(Some("rs_bbb"), Some("Thinking B1"), None),
        reasoning(Some("rs_bbb"), Some(" B2"), None),
    ]);
    assert_eq!(
        contents,
        [
            reasoning(Some("rs_aaa"), Some("Thinking A1 A2"), None),
            reasoning(Some("rs_bbb"), Some("Thinking B1 B2"), None),
        ]
    );
}

#[test]
fn test_coalesce_text_reasoning_one_pass_semantics() {
    let contents = joined(vec![
        reasoning(Some("rs_a"), Some("t1"), Some("sig1")),
        reasoning(None, Some("t2"), None),
        reasoning(None, None, Some("sig2")),
    ]);
    assert_eq!(
        contents,
        [reasoning(Some("rs_a"), Some("t1t2"), Some("sig2"))]
    );

    // Without any text there is no text, not an empty one.
    let contents = joined(vec![
        reasoning(None, None, None),
        reasoning(None, None, None),
    ]);
    assert_eq!(contents, [reasoning(None, None, None)]);
}

#[test]
fn test_coalesce_text_reasoning_empty_id_matches_repeated_add() {
    let parts = [
        reasoning(None, Some("a"), None),
        reasoning(Some(""), Some("b"), None),
    ];
    assert_eq!(joined(parts.clone().into()), [add(&parts[0], &parts[1])]);
    assert_eq!(body(&add(&parts[0], &parts[1])).id.as_deref(), Some(""));
}

#[test]
fn test_canonical_reasoning_marker_preserves_summary_boundary() {
    let marker = json!({"openai": {"reasoning_text": true}});
    let contents = joined(vec![
        with_properties(Content::reasoning("summary"), &marker),
        Content::reasoning("private reasoning"),
    ]);
    assert_eq!(texts(&contents), ["summary", "private reasoning"]);
}
