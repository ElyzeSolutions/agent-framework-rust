//! Annotations of a text and files in the result of a tool.

use agent_framework_core::types::Annotation;
use agent_framework_foundry_hosting_responses::testkit::{annotations, container_files};
use serde_json::{Value, json};

use crate::support::cites::{
    annotation, file_cite, file_note, page, result_with_meta, source_note, url, url_note, url_of,
};

#[test]
fn test_container_file_citations_ignore_malformed_metadata() {
    for files in [
        json!("not-json"),
        json!([{"file_id": "cfile_123"}]),
        json!(123),
    ] {
        let meta = json!({"container_id": "cntr_123", "container_file_citations": files});
        let result = result_with_meta("call_1", &meta);
        assert_eq!(container_files(&result), [], "{meta}");
    }
}

#[test]
fn test_container_file_citations_ignore_recursive_json() {
    let deep = "[".repeat(100_000) + &"]".repeat(100_000);
    let meta = json!({"container_id": "cntr_123", "container_file_citations": deep});
    assert_eq!(container_files(&result_with_meta("call_1", &meta)), []);
}

#[test]
fn test_framework_annotations_convert_all_responses_citation_variants() {
    let span =
        |start: u32, end: u32| json!({"type": "text_span", "start_index": start, "end_index": end});
    let source = "https://example.com/source";
    let notes = [
        page(source, "Source").with("annotated_regions", json!([span(0, 6), span(12, 18)])),
        file_note(),
        annotation(json!({
            "type": "citation", "file_id": "file_path_123", "additional_properties": {"index": 7},
        })),
        annotation(json!({
            "type": "citation", "file_id": "container_file_123", "url": "report.csv",
            "annotated_regions": [span(20, 30)],
            "additional_properties": {"container_id": "container_123"},
        })),
    ];
    let expected = [
        url_of(source, "Source", 0, 6),
        url_of(source, "Source", 12, 18),
        file_cite(),
        json!({"type": "file_path", "file_id": "file_path_123", "index": 7}),
        json!({
            "type": "container_file_citation", "container_id": "container_123",
            "file_id": "container_file_123", "filename": "report.csv", "start_index": 20, "end_index": 30,
        }),
    ];
    assert_eq!(annotations(&notes), expected);
}

#[test]
fn test_framework_annotations_respect_coordinate_space_without_raw_representation() {
    assert_eq!(annotations(&[url_note(0, 6)]), [url(0, 6)]);
    let content = url_note(0, 6).with("annotated_regions_coordinate_space", "content");
    assert_eq!(annotations(&[content]), [url(0, 6)]);
    assert_eq!(annotations(&[source_note(0, 6)]), [] as [Value; 0]);
}

#[test]
fn test_framework_annotations_preserve_file_citations_with_source_regions() {
    let regions = json!([{"type": "text_span", "start_index": 1, "end_index": 3}]);
    let note = file_note().with("annotated_regions", regions);
    let note = note.with("annotated_regions_coordinate_space", "source");
    assert_eq!(annotations(&[note]), [file_cite()]);
}

#[test]
fn test_framework_annotations_ignore_malformed_runtime_shapes() {
    let mixed = json!([
        null,
        "not-a-region",
        {"type": "source_block", "start_index": 0, "end_index": 5},
        {"type": "text_span", "start_index": true, "end_index": 5},
        {"type": "text_span", "start_index": -1, "end_index": 5},
        {"type": "text_span", "start_index": 8, "end_index": 7},
        {"type": "text_span", "start_index": 2, "end_index": 7},
    ]);
    let single = json!([{"type": "text_span", "start_index": 8, "end_index": 9}]);
    let notes = [
        page("https://example.com/mixed", "Mixed")
            .with("additional_properties", "not-a-mapping")
            .with("annotated_regions", mixed),
        page("https://example.com/non-string-title", "")
            .with("title", 42)
            .with("annotated_regions", single),
        page("https://example.com/string-regions", "")
            .with("annotated_regions", "not-a-sequence-of-regions"),
    ];
    let expected = [
        url_of("https://example.com/mixed", "Mixed", 2, 7),
        url_of("https://example.com/non-string-title", "", 8, 9),
    ];
    assert_eq!(annotations(&notes), expected);
}

#[test]
fn test_framework_annotations_ignore_unsupported_or_incomplete_values() {
    let notes: Vec<Annotation> = [
        json!({"type": "citation", "url": "https://example.com/no-span"}),
        json!({
            "type": "citation", "url": "https://example.com/invalid-span",
            "annotated_regions": [{"type": "text_span", "start_index": 0}],
        }),
        json!({"type": "citation", "file_id": "file-without-index"}),
        json!({"type": "citation", "file_id": "file-without-index", "url": "document.txt"}),
        json!({"type": "citation", "file_id": "file-1", "additional_properties": {"index": true}}),
        json!({"type": "citation", "file_id": "file-1", "additional_properties": {"index": -1}}),
        json!({"type": "other", "url": "https://example.com/unsupported"}),
    ]
    .into_iter()
    .map(annotation)
    .collect();
    assert_eq!(annotations(&notes), [] as [Value; 0]);
}
