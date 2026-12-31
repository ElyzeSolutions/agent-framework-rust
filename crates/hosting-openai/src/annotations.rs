//! Citations of a text, in the form of the API.

use agent_framework_core::types::{Annotation, CoordinateSpace, JsonMap};
use serde_json::{Value, json};

/// One entry for each citation, or one for each region of the text that it is about. A citation that the API has no form for is left out.
pub(crate) fn citations(notes: Option<&[Annotation]>) -> Vec<Value> {
    let notes = notes.unwrap_or_default().iter();
    let notes = notes.filter(|note| note.text("type") == Some("citation"));
    notes.flat_map(citation).collect()
}

fn citation(note: &Annotation) -> Vec<Value> {
    let properties = note.0.get("additional_properties");
    let property = |key: &str| properties?.get(key).filter(|value| !value.is_null());
    let filled = |text: Option<&str>| text.filter(|text| !text.is_empty()).map(str::to_owned);
    let (file, url) = (filled(note.text("file_id")), filled(note.url()));
    let entry = match (property("container_id"), file, url) {
        (Some(container), Some(file), url) => {
            json!({"type": "container_file_citation", "container_id": container, "file_id": file, "filename": url.unwrap_or_default()})
        }
        (_, None, Some(url)) => {
            json!({"type": "url_citation", "url": url, "title": note.title().unwrap_or_default()})
        }
        (_, Some(file), url) => {
            let index = property("index").cloned().unwrap_or_else(|| json!(0));
            let mut entry = json!({"type": "file_path", "file_id": file, "index": index});
            if let Some(name) = url.or_else(|| filled(note.title())) {
                entry = json!({"type": "file_citation", "file_id": file, "filename": name, "index": index});
            }
            // Both name a whole file and no place in the text.
            return vec![entry];
        }
        (_, None, None) => return Vec::new(),
    };
    let Value::Object(entry) = entry else {
        return Vec::new();
    };
    // The place in the source must not become a place in the answer.
    let spans = note.text_spans(CoordinateSpace::Content).into_iter();
    let with_span = |(start, end)| {
        let mut entry: JsonMap = entry.clone();
        entry.insert("start_index".to_owned(), Value::from(start));
        entry.insert("end_index".to_owned(), Value::from(end));
        Value::Object(entry)
    };
    spans.map(with_span).collect()
}
