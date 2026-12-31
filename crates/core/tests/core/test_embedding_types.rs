//! `test_embedding_types.py`.

use agent_framework_core::embedding::Vector;
use agent_framework_core::embedding::{Embedding, EmbeddingOptions, Embeddings};
use agent_framework_core::types::{JsonMap, UsageDetails};
use serde_json::{Value, json};

fn object(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("{other} is not an object"),
    }
}

/// Five embeddings, each with its number as the vector.
fn five() -> Embeddings {
    (0..5_u8).map(|number| [f32::from(number)]).collect()
}

#[test]
fn test_embedding_basic_construction() {
    let embedding = Embedding::new([0.1_f32, 0.2, 0.3]);
    assert_eq!(embedding.vector, Vector::F32(vec![0.1, 0.2, 0.3]));
    assert_eq!(embedding.model, None);
    assert_eq!(embedding.created_at, None);
    assert_eq!(embedding.additional_properties, JsonMap::new());
}

#[test]
fn test_embedding_construction_with_metadata() {
    let mut embedding = Embedding::new([0.1_f32, 0.2]).model("text-embedding-3-small");
    embedding.created_at = Some("2026-01-02T03:04:05Z".to_owned());
    embedding.additional_properties = object(json!({"key": "value"}));
    assert_eq!(embedding.model.as_deref(), Some("text-embedding-3-small"));
    assert_eq!(
        embedding.created_at.as_deref(),
        Some("2026-01-02T03:04:05Z")
    );
    assert_eq!(embedding.additional_properties["key"], "value");
}

#[test]
fn test_embedding_dimensions_computed_from_list() {
    let embedding = Embedding::new(vec![0.1_f32, 0.2, 0.3]);
    assert_eq!(embedding.dimensions(), Some(3));
}

#[test]
fn test_embedding_dimensions_computed_from_tuple() {
    let embedding = Embedding::new([0.1_f64, 0.2, 0.3, 0.4]);
    assert_eq!(embedding.dimensions(), Some(4));
}

#[test]
fn test_embedding_dimensions_computed_from_bytes() {
    let embedding = Embedding::new(Vector::U8(vec![0, 1, 2]));
    assert_eq!(embedding.dimensions(), Some(3));
}

#[test]
fn test_embedding_dimensions_explicit_overrides_computed() {
    let mut embedding = Embedding::new([0.1_f32, 0.2, 0.3]);
    embedding.given_dimensions = Some(1536);
    assert_eq!(embedding.dimensions(), Some(1536));
}

#[test]
fn test_embedding_dimensions_none_for_unknown_type() {
    let embedding = Embedding::new(Vector::source("not a list"));
    assert_eq!(embedding.dimensions(), None);
}

#[test]
fn test_embedding_dimensions_explicit_with_unknown_type() {
    let mut embedding = Embedding::new(Vector::source("not a list"));
    embedding.given_dimensions = Some(100);
    assert_eq!(embedding.dimensions(), Some(100));
}

#[test]
fn test_embedding_empty_vector() {
    let embedding = Embedding::new(Vector::F32(Vec::new()));
    assert_eq!(embedding.dimensions(), Some(0));
}

#[test]
fn test_embedding_int_vector() {
    let embedding = Embedding::new(Vector::I8(vec![1, 2, 3]));
    assert_eq!(embedding.vector, Vector::I8(vec![1, 2, 3]));
    assert_eq!(embedding.dimensions(), Some(3));
}

#[test]
fn test_generated_basic_construction() {
    let embeddings = Embeddings::default();
    assert_eq!(embeddings.len(), 0);
    assert_eq!(embeddings.options, None);
    assert_eq!(embeddings.usage, None);
    assert_eq!(embeddings.additional_properties, JsonMap::new());
}

#[test]
fn test_generated_construction_with_embeddings() {
    let items = vec![
        Embedding::new([0.1_f32, 0.2]),
        Embedding::new([0.3_f32, 0.4]),
    ];
    let embeddings = Embeddings::new(items);
    assert_eq!(embeddings.len(), 2);
    assert_eq!(embeddings[0].vector, Vector::from([0.1_f32, 0.2]));
    assert_eq!(embeddings[1].vector, Vector::from([0.3_f32, 0.4]));
}

#[test]
fn test_generated_construction_with_usage() {
    let mut usage = UsageDetails::new();
    usage.set("prompt_tokens", 10);
    usage.set("total_tokens", 10);
    let embeddings = Embeddings::new(vec![Embedding::new([0.1_f32]).model("test-model")]);
    let embeddings = embeddings.with_usage(usage.clone());
    assert_eq!(embeddings.usage, Some(usage));
}

#[test]
fn test_generated_construction_with_additional_properties() {
    let mut embeddings = Embeddings::default();
    embeddings.additional_properties = object(json!({"model": "test"}));
    assert_eq!(embeddings.additional_properties["model"], "test");
}

#[test]
fn test_generated_construction_with_options() {
    let options = EmbeddingOptions::new()
        .model("text-embedding-3-small")
        .dimensions(256);
    let embeddings = Embeddings::new(vec![Embedding::new([0.1_f32])]).with_options(options);
    let options = embeddings.options.unwrap();
    assert_eq!(options.model.as_deref(), Some("text-embedding-3-small"));
    assert_eq!(options.dimensions, Some(256));
}

#[test]
fn test_generated_list_behavior_iteration() {
    let embeddings = five();
    let by_reference: Vec<_> = (&embeddings)
        .into_iter()
        .map(|embedding| embedding.vector.clone())
        .collect();
    let expected = [0.0_f32, 1.0, 2.0, 3.0, 4.0].map(|number| Vector::from([number]));
    assert_eq!(by_reference, expected);
    let by_value: Vec<_> = embeddings.into_iter().map(|one| one.vector).collect();
    assert_eq!(by_value, expected);
}

#[test]
fn test_generated_list_behavior_indexing() {
    let embeddings: Embeddings = [[0.1_f32], [0.2]].into_iter().collect();
    assert_eq!(embeddings[0].vector, Vector::from([0.1_f32]));
    assert_eq!(embeddings.last().unwrap().vector, Vector::from([0.2_f32]));
}

#[test]
fn test_generated_list_behavior_slicing() {
    assert_eq!(five()[1..3].len(), 2);
}

#[test]
fn test_generated_list_behavior_append() {
    let mut embeddings = Embeddings::default();
    embeddings.items.push(Embedding::new([0.1_f32]));
    assert_eq!(embeddings.len(), 1);
}

#[test]
fn test_options_empty() {
    let options = EmbeddingOptions::new();
    assert_eq!(options.model, None);
    assert_eq!(serde_json::to_value(options).unwrap(), json!({}));
}

#[test]
fn test_options_with_model() {
    let options = EmbeddingOptions::new().model("text-embedding-3-small");
    assert_eq!(options.model.as_deref(), Some("text-embedding-3-small"));
}

#[test]
fn test_options_with_dimensions() {
    let options = EmbeddingOptions::new().dimensions(1536);
    assert_eq!(options.dimensions, Some(1536));
}

#[test]
fn test_options_with_all_fields() {
    let options = EmbeddingOptions::new()
        .model("text-embedding-3-small")
        .dimensions(1536);
    // The names of the Python options.
    let same = json!({"model": "text-embedding-3-small", "dimensions": 1536});
    assert_eq!(options, serde_json::from_value(same).unwrap());
}
