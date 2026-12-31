//! A collection makes the vectors of its records.

use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::embedding::EmbeddingOptions;
use agent_framework_vectors::{Definition, Field, FieldType, Generate, UpsertOptions, Vector};
use serde_json::json;

use crate::support::{FakeEmbedder, FakeStore, Record, assert_error, object};

fn task(name: &str) -> EmbeddingOptions {
    EmbeddingOptions::new().with("task_type", name)
}

fn only(names: &[&str]) -> UpsertOptions {
    let names = names.iter().map(|name| (*name).to_owned()).collect();
    UpsertOptions::new().generate(Generate::Only(names))
}

#[tokio::test]
async fn test_collection_serializes_records_and_generates_vectors() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    let record = Record::to_embed("one", "hello", "embed this");
    collection.upsert(&[record]).await.unwrap();
    let stored = store.stored("one");
    assert_eq!(
        stored.values,
        object(json!({"record_id": "one", "body": "hello"}))
    );
    assert_eq!(stored.vectors["vector"], [10.0_f32, 0.5].into());
    assert_eq!(embedder.texts(), ["embed this"]);
    assert_eq!(embedder.options(), EmbeddingOptions::new().dimensions(2));
}

#[tokio::test]
async fn test_upsert_embedding_options_are_merged_with_field_dimensions() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    let options =
        task("RETRIEVAL_DOCUMENT").with("extra_parameters", json!({"provider_flag": true}));
    let records = [Record::to_embed("one", "first", "document")];
    let given = UpsertOptions::new().embedding(options.clone());
    collection.upsert_with(&records, &given).await.unwrap();
    assert_eq!(embedder.options(), options.dimensions(2));
    assert_eq!(embedder.texts(), ["document"]);
    assert_eq!(store.stored("one").vectors["vector"], [8.0_f32, 0.5].into());

    let records = [Record::to_embed("two", "second", "document")];
    let wrong = UpsertOptions::new().embedding(EmbeddingOptions::new().dimensions(3));
    let written = collection.upsert_with(&records, &wrong).await;
    assert_error(
        written,
        ErrorKind::InvalidValue,
        "must match its declared dimensions",
    );
    assert_eq!(embedder.call_count(), 1);
    assert_eq!(store.seen().upserts, 1);
}

#[tokio::test]
async fn test_upsert_field_options_are_isolated_and_prevalidated() {
    let (first, second) = (FakeEmbedder::new(), FakeEmbedder::new());
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record_id"),
        Field::vector("first", 2).embedder(first.clone()),
        Field::vector("second", 2).embedder(second.clone()),
    ];
    let collection = FakeStore::of(Definition::new(fields).unwrap()).open::<JsonMap>();
    let records = &[object(
        json!({"id": "one", "first": "first text", "second": "second text"}),
    )];
    let (document, query) = (task("RETRIEVAL_DOCUMENT"), task("RETRIEVAL_QUERY"));

    let options = UpsertOptions::new().embedding(document.clone());
    collection.upsert_with(records, &options).await.unwrap();
    assert_eq!(first.options(), document.clone().dimensions(2));
    assert_eq!(second.options(), document.clone().dimensions(2));

    let options = UpsertOptions::new()
        .embedding_of("first", document.clone())
        .embedding_of("second", query.clone());
    collection.upsert_with(records, &options).await.unwrap();
    assert_eq!(first.options(), document.dimensions(2));
    assert_eq!(second.options(), query.dimensions(2));

    let empty = EmbeddingOptions::new;
    let cases = [
        // No client runs when the options of a later field are wrong.
        (
            UpsertOptions::new().embedding_of("second", empty().dimensions(3)),
            "'second' must match its declared dimensions",
        ),
        (
            UpsertOptions::new().embedding_of("missing", empty()),
            "non-generated vector field",
        ),
        (
            only(&["first"]).embedding_of("second", empty()),
            "non-generated vector field",
        ),
        (
            UpsertOptions::keep_vectors().embedding(empty()),
            "require records and generated vector fields",
        ),
    ];
    for (options, message) in cases {
        let written = collection.upsert_with(records, &options).await;
        assert_error(written, ErrorKind::InvalidValue, message);
    }
    assert_eq!((first.call_count(), second.call_count()), (2, 2));
}

/// Python gives a ready vector to the embedding client. No client can use it, so here it is an error that names the way out.
#[tokio::test]
async fn test_upsert_controls_embedding_generation() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    let ready = [Record::with_vector("preserved", "text", &[1.0, 0.0])];
    let written = collection.upsert(&ready).await;
    assert_error(written, ErrorKind::InvalidType, "Use Generate::None");

    collection
        .upsert_with(&ready, &UpsertOptions::keep_vectors())
        .await
        .unwrap();
    assert_eq!(embedder.call_count(), 0);
    assert_eq!(
        store.stored("preserved").vectors["vector"],
        [1.0_f32, 0.0].into()
    );

    let written = store.records().upsert(&ready).await;
    assert_error(
        written,
        ErrorKind::InvalidValue,
        "has no embedding generator. Use Generate::None",
    );
}

#[tokio::test]
async fn test_upsert_checks_generated_dimensions_instead_of_replaced_input() {
    let store = FakeStore::new();
    let collection = store.records().with_embedder(FakeEmbedder::new());
    // The text is no vector of two numbers, and that is fine.
    let record = Record::to_embed("replaced", "text", "x");
    collection
        .upsert(std::slice::from_ref(&record))
        .await
        .unwrap();
    assert_eq!(
        store.stored("replaced").vectors["vector"].dimensions(),
        Some(2)
    );
    assert_eq!(record.vector, Some(Vector::source("x")));
}

#[tokio::test]
async fn test_upsert_rejects_generated_dimension_mismatch_before_writing() {
    let store = FakeStore::new();
    let embedder =
        FakeEmbedder::with(|_| Ok([vec![1.0_f32, 0.0], vec![1.0]].into_iter().collect()));
    let collection = store.records().with_embedder(embedder);
    let records = ["valid", "invalid"].map(|id| Record::to_embed(id, "text", "source"));
    let written = collection.upsert(&records).await;
    let message = "Record at index 1, vector field 'vector' expects 2 dimensions; got 1";
    assert_error(written, ErrorKind::InvalidValue, message);
    assert_eq!(store.seen().upserts, 0);
}

#[tokio::test]
async fn test_serialization_selects_vector_fields_for_generation() {
    let embedder = FakeEmbedder::new();
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record_id"),
        Field::vector("local_vector", 2).embedder(embedder.clone()),
        Field::vector("provider_vector", 2),
    ];
    let store = FakeStore::of(Definition::new(fields).unwrap());
    let collection = store.open::<JsonMap>();
    let record = |provider_vector: serde_json::Value| {
        let local_vector = "embed locally";
        [object(
            json!({"id": "one", "local_vector": local_vector, "provider_vector": provider_vector}),
        )]
    };
    let options = only(&["local_vector"]);
    let records = record(json!("send to provider"));
    collection.upsert_with(&records, &options).await.unwrap();
    let vectors = store.stored("one").vectors;
    assert_eq!(vectors["local_vector"], [13.0_f32, 0.5].into());
    assert_eq!(
        vectors["provider_vector"],
        Vector::source("send to provider")
    );
    assert_eq!(embedder.texts(), ["embed locally"]);

    let written = collection
        .upsert_with(&record(json!([1.0])), &options)
        .await;
    let message = "vector field 'provider_vector' expects 2 dimensions; got 1";
    assert_error(written, ErrorKind::InvalidValue, message);
    let written = collection.upsert_with(&records, &only(&["missing"])).await;
    assert_error(written, ErrorKind::InvalidValue, "Unknown vector field");
    let written = collection
        .upsert_with(&records, &only(&["local_vector"; 2]))
        .await;
    assert_error(written, ErrorKind::InvalidValue, "must be unique");
}
