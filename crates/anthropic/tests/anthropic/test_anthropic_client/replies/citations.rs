//! Where a text comes from.

use agent_framework_core::types::{Annotation, CoordinateSpace};
use serde_json::{Value, json};

use crate::answers::{content, delta, open_block, stream_blocks};
use crate::requests::map;

fn noted(citation: Value) -> Annotation {
    let block = json!({"type": "text", "text": "Answer", "citations": [citation]});
    let notes = content(block).annotations.unwrap();
    let [note] = <[_; 1]>::try_from(notes).unwrap();
    assert_eq!(note.text("type"), Some("citation"));
    note
}

#[test]
fn test_parse_citations_char_location() {
    let note = noted(json!({
        "type": "char_location", "document_title": "Source Title", "cited_text": "Citation snippet",
        "start_char_index": 0, "end_char_index": 10, "file_id": null,
    }));
    assert_eq!(note.text("snippet"), Some("Citation snippet"));
    assert!(!note.0.contains_key("file_id"));
}

#[test]
fn test_parse_citations_page_location() {
    let note = noted(json!({
        "type": "page_location", "document_title": "Document Title", "cited_text": "Cited text from page",
        "start_page_number": 1, "end_page_number": 3, "file_id": "file_1",
    }));
    assert_eq!(note.title(), Some("Document Title"));
    assert_eq!(note.text("file_id"), Some("file_1"));
}

#[test]
fn test_parse_citations_content_block_location() {
    let note = noted(json!({
        "type": "content_block_location", "document_title": "Document Title",
        "cited_text": "Cited text from content blocks", "start_block_index": 0, "end_block_index": 2,
    }));
    assert_eq!(note.text("snippet"), Some("Cited text from content blocks"));
}

#[test]
fn test_parse_citations_web_search_location() {
    let note = noted(json!({
        "type": "web_search_result_location", "title": "Search Result",
        "cited_text": "Cited text from search", "url": "https://example.com",
    }));
    assert_eq!(
        (note.title(), note.url()),
        (Some("Search Result"), Some("https://example.com"))
    );
}

#[test]
fn test_parse_citations_search_result_location() {
    let note = noted(json!({
        "type": "search_result_location", "title": "Search Result", "cited_text": "Cited text",
        "source": "https://source.com", "start_block_index": 0, "end_block_index": 1,
    }));
    assert_eq!(
        (note.title(), note.url()),
        (Some("Search Result"), Some("https://source.com"))
    );
}

#[test]
fn test_parse_citations_char_location_uses_document_title() {
    let note = noted(json!({
        "type": "char_location", "cited_text": "The sky is blue.", "document_index": 0,
        "document_title": "Facts", "start_char_index": 0, "end_char_index": 16, "file_id": null,
    }));
    assert_eq!(note.title(), Some("Facts"));
    assert_eq!(note.text("snippet"), Some("The sky is blue."));
    let region = json!([{"type": "text_span", "start_index": 0, "end_index": 16}]);
    assert_eq!(note.0["annotated_regions"], region);
}

#[test]
fn test_streaming_citations_delta_surfaces_annotations() {
    let snippet = "Paris is sunny today.";
    let of_text = json!({
        "type": "char_location", "cited_text": snippet, "document_index": 0,
        "document_title": "Weather report", "start_char_index": 0, "end_char_index": 21, "file_id": null,
    });
    let of_web = json!({
        "type": "web_search_result_location", "url": "https://example.com/paris", "title": "Paris weather",
        "cited_text": snippet, "encrypted_index": "enc-1",
    });
    let cited =
        |citation: Value| delta(0, json!({"type": "citations_delta", "citation": citation}));
    let events = [
        open_block(0, json!({"type": "text", "text": "", "citations": null})),
        cited(of_text),
        cited(of_web),
        delta(
            0,
            json!({"type": "text_delta", "text": "It is sunny in Paris."}),
        ),
    ];
    let read = stream_blocks(&events, "end_turn");
    assert_eq!(read.answer().text(), "It is sunny in Paris.");
    let contents = read.contents();
    let notes: Vec<_> = contents
        .iter()
        .flat_map(|it| it.annotations.iter().flatten())
        .collect();
    let titles: Vec<_> = notes.iter().map(|note| note.title().unwrap()).collect();
    assert_eq!(titles, ["Weather report", "Paris weather"]);
    assert_eq!(notes[1].url(), Some("https://example.com/paris"));
    assert!(
        notes
            .iter()
            .all(|note| note.text("snippet") == Some(snippet))
    );
}

#[test]
fn test_parse_citations_marks_source_coordinate_space() {
    for (kind, places, span) in [
        (
            "char_location",
            json!({"start_char_index": 2, "end_char_index": 12}),
            Some((2, 12)),
        ),
        (
            "page_location",
            json!({"start_page_number": 1, "end_page_number": 3}),
            Some((1, 3)),
        ),
        (
            "content_block_location",
            json!({"start_block_index": 0, "end_block_index": 2}),
            Some((0, 2)),
        ),
        (
            "search_result_location",
            json!({"start_block_index": 3, "end_block_index": 5}),
            Some((3, 5)),
        ),
        ("web_search_result_location", json!({}), None),
    ] {
        let mut citation = map(places);
        citation.insert("type".into(), kind.into());
        citation.insert("cited_text".into(), "Cited text".into());
        let note = noted(citation.into());
        let expected: Vec<_> = span.into_iter().collect();
        assert_eq!(note.text_spans(CoordinateSpace::Source), expected, "{kind}");
        assert_eq!(note.0.contains_key("annotated_regions"), span.is_some());
        let space = note.text("annotated_regions_coordinate_space");
        assert_eq!(space, span.map(|_| "source"));
    }
}
