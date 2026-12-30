//! Notes on a content.

use agent_framework_types::{Annotation, Content, CoordinateSpace};
use serde_json::{Value, json};

use super::{object, reread};

#[test]
fn test_annotations_models_and_roundtrip() {
    let region = json!({"type": "text_span", "start_index": 0, "end_index": 5});
    let citation = Annotation::citation()
        .with("title", "Doc")
        .with("url", "http://example.com")
        .with("snippet", "Snippet")
        .with("annotated_regions", json!([region]));
    let content = Content::text("hello")
        .with_property("v", 1)
        .with_annotation(citation);

    let annotations = reread(&content).annotations.unwrap();
    let [loaded] = annotations.as_slice() else {
        panic!("{annotations:?}")
    };
    assert_eq!(loaded.text("type"), Some("citation"));
    assert_eq!(loaded.title(), Some("Doc"));
    assert_eq!(loaded.url(), Some("http://example.com"));
    assert_eq!(loaded.text("snippet"), Some("Snippet"));
    assert_eq!(loaded.0["annotated_regions"], json!([region]));
    assert_eq!(loaded.text_spans(CoordinateSpace::Content), [(0, 5)]);
}

#[test]
fn test_text_content_with_annotations_serialization() {
    let citation = |number: u32, start: u32, end: u32| {
        Annotation::citation()
            .with("title", format!("Citation {number}"))
            .with("url", format!("http://example.com/{number}"))
            .with(
                "annotated_regions",
                json!([{"type": "text_span", "start_index": start, "end_index": end}]),
            )
    };
    let content = Content::text("Hello world")
        .with_annotation(citation(1, 0, 5))
        .with_annotation(citation(2, 6, 11).with("annotated_regions_coordinate_space", "source"));

    let data = serde_json::to_value(&content).unwrap();
    assert_eq!(data["annotations"].as_array().unwrap().len(), 2);
    assert_eq!(data["annotations"][0]["title"], "Citation 1");
    assert_eq!(data["annotations"][1]["title"], "Citation 2");
    let space = &data["annotations"][1]["annotated_regions_coordinate_space"];
    assert_eq!(space, "source");

    let restored = reread(&content);
    assert_eq!(restored, content);
    let annotations = restored.annotations.unwrap();
    assert_eq!(annotations[0].title(), Some("Citation 1"));
    assert_eq!(annotations[1].title(), Some("Citation 2"));
    assert_eq!(
        annotations[0].text_spans(CoordinateSpace::Content),
        [(0, 5)]
    );
    assert_eq!(
        annotations[1].text_spans(CoordinateSpace::Source),
        [(6, 11)]
    );
}

#[test]
fn test_get_annotation_text_span_regions_filters_coordinate_space_and_invalid_regions() {
    let span = |start: Value| json!({"type": "text_span", "start_index": start, "end_index": 7});
    let annotation = Annotation(object(json!({
        "type": "citation",
        "annotated_regions_coordinate_space": "source",
        "annotated_regions": [
            span(json!(2)),
            span(json!(true)),
            span(json!(-1)),
            span(json!(8)),
            {"type": "source_block", "start_index": 0, "end_index": 1},
            null,
        ],
    })));

    assert_eq!(annotation.text_spans(CoordinateSpace::Content), []);
    assert_eq!(annotation.text_spans(CoordinateSpace::Source), [(2, 7)]);
}
