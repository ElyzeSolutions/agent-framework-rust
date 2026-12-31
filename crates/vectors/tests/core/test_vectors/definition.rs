//! Fields and definitions.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Definition, Element, Field, FieldType, IndexKind, Metric};
use serde_json::json;

use crate::support::{assert_error, definition};

fn key() -> Field {
    Field::key("id", FieldType::Text)
}

fn text(name: &str) -> Field {
    Field::data(name, FieldType::Text)
}

#[test]
fn test_vector_literal_types_and_distance_directions() {
    assert_eq!(IndexKind::from("hnsw"), IndexKind::Hnsw);
    assert_eq!(IndexKind::Hnsw.as_str(), "hnsw");
    assert_eq!(Metric::from("cosine_similarity"), Metric::CosineSimilarity);
    assert_eq!(Metric::CosineSimilarity.as_str(), "cosine_similarity");
    assert!(Metric::CosineSimilarity.reaches(0.5, 0.5));
    assert!(!Metric::CosineSimilarity.reaches(0.4, 0.5));
    assert!(Metric::CosineDistance.reaches(0.5, 0.5));
    assert!(!Metric::CosineDistance.reaches(0.6, 0.5));
}

#[test]
fn test_vector_field_validates_vector_options() {
    let wrong = ErrorKind::InvalidValue;
    let vector = || Field::vector("vector", 3);
    let define = |field: Field| Definition::new([key(), field]);
    assert_error(define(Field::vector("vector", 0)), wrong, "positive");
    let misplaced = [
        text("text").element(Element::Int8),
        text("text").index(IndexKind::Hnsw),
        text("text").metric(Metric::Hamming),
    ];
    for field in misplaced {
        assert_error(define(field), wrong, "Vector-only");
    }
    assert_error(
        define(text("text").auto_generated()),
        wrong,
        "Only key fields",
    );
    assert_error(define(vector().indexed()), wrong, "Only data fields");
    assert_error(
        define(vector().full_text_indexed()),
        wrong,
        "Only data fields",
    );

    let field = vector()
        .index("provider.custom_index".into())
        .metric("provider.custom_distance".into())
        .provider_option("index", json!({"ef_construction": 200}));
    let definition = define(field).unwrap();
    let (field, vector) = definition.vector(None).unwrap();
    assert_eq!(vector.index.as_str(), "provider.custom_index");
    assert_eq!(vector.metric.as_str(), "provider.custom_distance");
    assert_eq!(field.provider_options()["index"]["ef_construction"], 200);
}

#[test]
fn test_collection_definition_exposes_fields() {
    let definition = definition();
    let names = |fields: Vec<&Field>| -> Vec<(String, String)> {
        let names = |field: &&Field| (field.name().to_owned(), field.storage_name().to_owned());
        fields.iter().map(names).collect()
    };
    let pair = |name: &str, storage: &str| (name.to_owned(), storage.to_owned());

    assert_eq!(definition.collection_name(), Some("records"));
    assert_eq!(names(vec![definition.key()]), [pair("id", "record_id")]);
    let all = [
        pair("id", "record_id"),
        pair("text", "body"),
        pair("vector", "vector"),
    ];
    assert_eq!(names(definition.fields().iter().collect()), all);
    assert_eq!(names(definition.data().collect()), [pair("text", "body")]);
    let vectors: Vec<_> = definition.vectors().collect();
    let [(field, vector)] = vectors[..] else {
        panic!("there is one vector");
    };
    assert_eq!(field.name(), "vector");
    assert_eq!(vector.dimensions, 2);
    assert_eq!(vector.element, Element::Float32);
    assert_eq!(vector.index, IndexKind::Hnsw);
    assert_eq!(vector.metric, Metric::CosineSimilarity);
    assert_eq!(field.provider_options()["index"]["ef_construction"], 200);
    assert!(!definition.key().is_auto_generated());
}

#[test]
fn test_collection_definition_rejects_invalid_fields() {
    let hidden = [
        key().stored_as("record_id"),
        text("record_id").stored_as("body"),
    ];
    let cases = [
        (vec![], "at least one"),
        (vec![text("text")], "exactly one key"),
        (
            vec![key(), Field::key("other_id", FieldType::Text)],
            "exactly one key",
        ),
        (vec![key(), text("id")], "must be unique"),
        (
            hidden.into(),
            "storage name cannot match another field's model name",
        ),
    ];
    for (fields, message) in cases {
        assert_error(Definition::new(fields), ErrorKind::InvalidValue, message);
    }
}

#[test]
fn test_additional_field_and_definition_validation_paths() {
    let wrong = ErrorKind::InvalidValue;
    let unnamed = Definition::new([Field::key("", FieldType::Text)]);
    assert_error(unnamed, wrong, "must not be empty");
    let same = [key().stored_as("same"), text("text").stored_as("same")];
    assert_error(Definition::new(same), wrong, "storage names must be unique");

    let definition = definition();
    let (field, _) = definition.vector(Some("vector")).unwrap();
    assert_eq!(field.name(), "vector");
    assert!(definition.vector(Some("missing")).is_none());
}
