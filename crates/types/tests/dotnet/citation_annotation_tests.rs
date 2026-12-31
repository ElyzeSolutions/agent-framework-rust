//! `Contents/CitationAnnotationTests.cs`

use agent_framework_types::{Annotation, Content, CoordinateSpace};
use serde_json::{Value, from_value, json};

use crate::support::is_saved;

fn saved() -> Value {
    json!({
        "type": "citation",
        "title": "My Source",
        "url": "https://example.com/source",
        "file_id": "file-123",
        "tool_name": "web_search",
        "snippet": "relevant excerpt",
        "annotated_regions": [{"type": "text_span", "start_index": 10, "end_index": 25}],
        "additional_properties": {"key": "val"},
    })
}

#[test]
fn serialization_roundtrips() {
    let annotation = Annotation::citation()
        .with("title", "My Source")
        .with("url", "https://example.com/source")
        .with("file_id", "file-123")
        .with("tool_name", "web_search")
        .with("snippet", "relevant excerpt")
        .with("annotated_regions", saved()["annotated_regions"].clone())
        .with("additional_properties", json!({"key": "val"}));
    is_saved(&annotation, &saved());
    let text = Content::text("x").with_annotation(annotation);
    let mut whole = json!({"type": "text", "text": "x", "additional_properties": {}});
    whole["annotations"] = json!([saved()]);
    is_saved(&text, &whole);
}

#[test]
fn json_deserialization_known_payload() {
    let read: Annotation = from_value(saved()).unwrap();
    assert_eq!(read.title(), Some("My Source"));
    assert_eq!(read.url(), Some("https://example.com/source"));
    assert_eq!(read.text("file_id"), Some("file-123"));
    assert_eq!(read.text("tool_name"), Some("web_search"));
    assert_eq!(read.text("snippet"), Some("relevant excerpt"));
    assert_eq!(read.text_spans(CoordinateSpace::Content), [(10, 25)]);
    assert_eq!(read.0["additional_properties"], json!({"key": "val"}));
}
