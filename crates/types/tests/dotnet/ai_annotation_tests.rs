//! `Contents/AIAnnotationTests.cs`

use agent_framework_types::{Annotation, CoordinateSpace};
use serde_json::json;

use crate::support::is_saved;

/// An annotation without a type is kept too.
#[test]
fn serialization_roundtrips() {
    let region = json!({"type": "text_span", "start_index": 10, "end_index": 42});
    let annotation = Annotation::default()
        .with("annotated_regions", json!([region]))
        .with("additional_properties", json!({"key": "value"}));
    let saved = json!({"annotated_regions": [region], "additional_properties": {"key": "value"}});
    is_saved(&annotation, &saved);
    let spans = annotation.text_spans(CoordinateSpace::Content);
    assert_eq!(spans, [(10, 42)]);
}
