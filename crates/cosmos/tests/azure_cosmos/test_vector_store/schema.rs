//! The policies of a container for a definition.

use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, Filter, IndexKind, List, Metric,
};
use serde_json::{Value, json};

use crate::support::Fake;
use crate::support::vectors::{
    OPTIONS, collection_of, definition_with, open, store, two_vectors, with_options,
};

/// The description that the store gives to the service.
async fn created(definition: Definition) -> Value {
    let (fake, _) = collection_of(definition).await;
    fake.spec("items")
}

fn indexes(spec: &Value) -> &Value {
    &spec["indexingPolicy"]["vectorIndexes"]
}

fn excluded(spec: &Value) -> Vec<&str> {
    let paths = spec["indexingPolicy"]["excludedPaths"].as_array().unwrap();
    let paths = paths.iter().map(|entry| entry["path"].as_str().unwrap());
    paths.collect()
}

#[tokio::test]
async fn test_default_and_multi_vector_schema() {
    let spec = created(two_vectors(|field| field)).await;
    let expected = json!([
        { "path": "/embedding", "dataType": "float32", "distanceFunction": "cosine", "dimensions": 3 },
        { "path": "/otherEmbedding", "dataType": "uint8", "distanceFunction": "euclidean", "dimensions": 3 },
    ]);
    assert_eq!(spec["vectorEmbeddingPolicy"]["vectorEmbeddings"], expected);
    let expected = json!([
        { "path": "/embedding", "type": "quantizedFlat" },
        { "path": "/otherEmbedding", "type": "diskANN" },
    ]);
    assert_eq!(*indexes(&spec), expected);
    let expected = ["/_etag/?", "/embedding/*", "/otherEmbedding/*"];
    assert_eq!(excluded(&spec), expected);
}

#[tokio::test]
async fn test_vector_schema_tuning_annotations() {
    let options = json!({
        "data_type": "int8",
        "quantizer_type": "spherical",
        "quantization_byte_size": 256,
        "indexing_search_list_size": 200,
    });
    let spec = created(with_options(512, IndexKind::DiskAnn, options).unwrap()).await;
    let embeddings = &spec["vectorEmbeddingPolicy"]["vectorEmbeddings"];
    assert_eq!(embeddings[0]["dataType"], "int8");
    let expected = json!([{
        "path": "/embedding",
        "type": "diskANN",
        "quantizerType": "spherical",
        "quantizationByteSize": 256,
        "indexingSearchListSize": 200,
    }]);
    assert_eq!(*indexes(&spec), expected);
}

#[tokio::test]
async fn test_declared_data_storage_names_are_escaped_and_unindexed_paths_are_excluded() {
    let name = r#"content"] WHERE true --"#;
    let definition = Definition::new([
        Field::key("key", FieldType::Text).stored_as("id"),
        Field::data("text", FieldType::Text).stored_as(name),
        Field::vector("vector", 3).stored_as("embedding"),
    ]);
    let (fake, table) = collection_of(definition.unwrap().named("items")).await;
    let spec = fake.spec("items");
    assert_eq!(excluded(&spec)[1], r#"/"content\"] WHERE true --"/*"#);
    table.list(List::new()).await.unwrap();
    let query = fake.queries()[0].query().to_owned();
    assert!(
        query.contains(r#": c["content\"] WHERE true --"]"#),
        "{query}"
    );
    let filter = Filter::eq("text", "value");
    let error = table.list(List::new().filter(filter)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(
        error.message().contains("excluded from indexing"),
        "{error}"
    );
}

fn refusal(definition: Result<Definition>) -> (ErrorKind, String) {
    let fake = Fake::new();
    let result = definition.and_then(|definition| open(&store(&fake), definition).map(drop));
    let error = result.unwrap_err();
    assert_eq!(fake.seen().len(), 0);
    (error.kind(), error.message().to_owned())
}

#[test]
fn test_invalid_collection_schema() {
    let key = || Field::key("key", FieldType::Text).stored_as("id");
    for (fields, expected) in [
        (
            vec![
                Field::key("key", FieldType::Text),
                Field::vector("vector", 3),
            ],
            "storage name 'id'",
        ),
        (
            vec![
                Field::key("key", FieldType::Integer).stored_as("id"),
                Field::vector("vector", 3),
            ],
            "Key field type",
        ),
        (vec![key()], "at least one vector"),
        (
            vec![key(), Field::vector("nested", 3).stored_as("a.b")],
            "top-level ASCII",
        ),
    ] {
        let definition = Definition::new(fields).map(|definition| definition.named("items"));
        let (kind, text) = refusal(definition);
        assert_eq!(kind, ErrorKind::InvalidValue);
        assert!(text.contains(expected), "{text}");
    }
}

/// An option with a wrong type is a wrong value in Rust: one reader checks the name and the type.
#[test]
fn test_invalid_vector_schema() {
    use ErrorKind::{InvalidValue, Unsupported};
    let kind =
        |index: IndexKind, dimensions| definition_with(dimensions, |field| field.index(index));
    let element = |element: Element| definition_with(3, |field| field.element(element));
    let disk = |dimensions, options| with_options(dimensions, IndexKind::DiskAnn, options);
    for (definition, expected_kind, expected) in [
        (kind(IndexKind::Flat, 506), InvalidValue, "at most 505"),
        (kind(IndexKind::DiskAnn, 4097), InvalidValue, "at most 4096"),
        (kind(IndexKind::Hnsw, 3), Unsupported, "index kind"),
        (
            definition_with(3, |field| field.metric(Metric::CosineDistance)),
            Unsupported,
            "metric",
        ),
        (element(Element::Float16), InvalidValue, "Vector field"),
        (element(Element::Float64), InvalidValue, "Vector field"),
        (
            with_options(3, IndexKind::Default, json!({ "data_type": "float16" })),
            Unsupported,
            "float32, int8, or uint8",
        ),
        (
            with_options(3, IndexKind::Default, json!({ "unknown": 1 })),
            InvalidValue,
            "unknown field `unknown`",
        ),
        (
            with_options(3, IndexKind::Default, json!({ "data_type": 1 })),
            InvalidValue,
            "expected a string",
        ),
        (
            with_options(3, IndexKind::Flat, json!({ "quantizer_type": "product" })),
            InvalidValue,
            "quantizer_type",
        ),
        (
            with_options(
                3,
                IndexKind::QuantizedFlat,
                json!({ "indexing_search_list_size": 100 }),
            ),
            InvalidValue,
            "diskANN",
        ),
        (
            disk(1536, json!({ "quantization_byte_size": 513 })),
            InvalidValue,
            "between 4 and 512",
        ),
        (
            disk(1536, json!({ "quantization_byte_size": 3 })),
            InvalidValue,
            "between 4 and 512",
        ),
        (
            disk(8, json!({ "quantization_byte_size": 9 })),
            InvalidValue,
            "between 4 and 8",
        ),
        (
            disk(3, json!({ "indexing_search_list_size": 24 })),
            InvalidValue,
            "between 25 and 500",
        ),
    ] {
        let (kind, text) = refusal(definition);
        assert_eq!(kind, expected_kind, "{text}");
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn test_float16_schema_rejected_before_container_io() {
    let with = |element: Element, options: Value| {
        definition_with(3, |field| {
            field.element(element).provider_option(OPTIONS, options)
        })
    };
    for (definition, expected) in [
        (with(Element::Float16, Value::Null), "Vector field"),
        (
            with(Element::Float32, json!({ "data_type": "float16" })),
            "float32, int8, or uint8",
        ),
        (
            with(Element::Float16, json!({ "data_type": "float32" })),
            "Vector field",
        ),
    ] {
        let (_, text) = refusal(definition);
        assert!(text.contains(expected), "{text}");
    }
}

#[tokio::test]
async fn test_vector_schema_tuning_boundaries() {
    let options = json!({ "quantization_byte_size": 4, "indexing_search_list_size": 25 });
    let spec = created(with_options(4, IndexKind::DiskAnn, options).unwrap()).await;
    let expected = json!([{
        "path": "/embedding",
        "type": "diskANN",
        "quantizationByteSize": 4,
        "indexingSearchListSize": 25,
    }]);
    assert_eq!(*indexes(&spec), expected);
}
