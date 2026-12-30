//! Citations of an assistant text, in the form of the service.

use agent_framework_core::types::{Annotation, CoordinateSpace};
use serde_json::Value;

use super::item::{Item, is_set, not_empty};

/// Each citation gives one entry, or one entry for each region of the text.
pub(super) fn write(annotations: Option<&[Annotation]>) -> Vec<Value> {
    let mut out = Vec::new();
    for note in annotations.unwrap_or_default() {
        if note.text("type") == Some("citation") {
            citation(note, &mut out);
        }
    }
    out
}

fn citation(note: &Annotation, out: &mut Vec<Value>) {
    let properties = note.0.get("additional_properties");
    let property = |key: &str| properties?.get(key).filter(|value| !value.is_null());
    let file = not_empty(note.text("file_id"));
    let url = not_empty(note.url());
    // The place in the source must not become a place in the answer.
    let spans = note.text_spans(CoordinateSpace::Content);
    let with_span = |item: Item, (start, end)| {
        let item = item.with("start_index", start).with("end_index", end);
        Value::from(item)
    };
    match (property("container_id").filter(|id| is_set(id)), file, url) {
        (Some(container), Some(file), url) => out.extend(spans.into_iter().map(|span| {
            let item = Item::new("container_file_citation")
                .with("container_id", container.clone())
                .with("file_id", file)
                .maybe("filename", url);
            with_span(item, span)
        })),
        (_, None, Some(url)) => out.extend(spans.into_iter().map(|span| {
            let item = Item::new("url_citation")
                .with("url", url)
                .with("title", note.title().unwrap_or_default());
            with_span(item, span)
        })),
        (_, Some(file), url) => {
            let kind = if url.is_some() {
                "file_citation"
            } else {
                "file_path"
            };
            let item = Item::new(kind)
                .with("file_id", file)
                .maybe("filename", url)
                .maybe("index", property("index").cloned());
            out.push(item.into());
        }
        (_, None, None) => {}
    }
}
