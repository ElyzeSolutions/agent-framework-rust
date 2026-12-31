//! Where a text comes from.

use agent_framework_core::types::Annotation;
use serde_json::{Value, json};

use super::json::Fields;

/// The citations of a text block, or the one of a delta.
pub(super) fn of(block: &Value) -> Option<Vec<Annotation>> {
    let all: Vec<_> = match block.field("citation") {
        Some(one) if block.kind() == "citations_delta" => vec![citation(one)],
        _ => block.list("citations").iter().map(citation).collect(),
    };
    (!all.is_empty()).then_some(all)
}

fn citation(source: &Value) -> Annotation {
    let copy = |mut note: Annotation, fields: &[(&str, &str)]| {
        for (key, field) in fields {
            if let Some(value) = source.field(field) {
                note = note.with(*key, value.clone());
            }
        }
        note
    };
    let document = [("title", "document_title"), ("snippet", "cited_text")];
    let page = [("title", "title"), ("snippet", "cited_text")];
    let (fields, places) = match source.kind() {
        "char_location" => (document, Some(("start_char_index", "end_char_index"))),
        "page_location" => (document, Some(("start_page_number", "end_page_number"))),
        "content_block_location" => (document, Some(("start_block_index", "end_block_index"))),
        "web_search_result_location" => (page, None),
        "search_result_location" => (page, Some(("start_block_index", "end_block_index"))),
        kind => {
            tracing::debug!(kind, "a citation of an unknown type");
            return Annotation::citation();
        }
    };
    let mut note = copy(Annotation::citation(), &fields);
    if source.filled("file_id").is_some() {
        note = copy(note, &[("file_id", "file_id")]);
    }
    note = copy(note, &[("url", "url"), ("url", "source")]);
    let span = places.and_then(|(start, end)| Some((source.number(start)?, source.number(end)?)));
    match span {
        Some((start, end)) => region(note, start, end),
        None => note,
    }
}

/// Adds a place in the source. It is no place in the text of the answer.
pub(super) fn region(note: Annotation, start: i64, end: i64) -> Annotation {
    let region = json!([{"type": "text_span", "start_index": start, "end_index": end}]);
    note.with("annotated_regions", region)
        .with("annotated_regions_coordinate_space", "source")
}
