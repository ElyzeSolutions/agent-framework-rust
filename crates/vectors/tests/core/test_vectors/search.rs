//! Search in a collection.

use agent_framework_types::{Error, ErrorKind};
use agent_framework_vectors::embedding::EmbeddingOptions;
use agent_framework_vectors::store::{Condition, FieldCondition, SearchResult, StoredRecord, Test};
use agent_framework_vectors::{
    Bits, Collection, Definition, Element, Field, FieldType, Filter, InMemoryStore, Metric, Param,
    ParamType, Search, SearchMode, UpsertOptions, Vector,
};
use serde_json::json;

use crate::support::{FakeEmbedder, FakeStore, Record, assert_error, stored};

const VECTOR: [f32; 2] = [1.0, 0.0];

fn task() -> EmbeddingOptions {
    EmbeddingOptions::new().with("task_type", "RETRIEVAL_QUERY")
}

fn field_of(condition: &Condition) -> &FieldCondition {
    match condition {
        Condition::Field(condition) => condition,
        other => panic!("{other:?} is not a condition for one field"),
    }
}

#[tokio::test]
async fn test_vector_search_generates_query_vector_and_forwards_threshold() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    let records = [
        Record::to_embed("one", "first", "first"),
        Record::to_embed("two", "second", "second"),
    ];
    collection.upsert(&records).await.unwrap();
    let search = Search::text("find this").score_threshold(0.5);
    let results = collection.search(search).await.unwrap();
    assert_eq!(results.metadata["mock_count"], 2);
    assert_eq!(embedder.texts(), ["find this"]);
    let request = store.last_search();
    assert_eq!(request.vector, Some([9.0_f32, 0.5].into()));
    assert_eq!(request.score_threshold, Some(0.5));
    let results = results.collect().await.unwrap();
    let found: Vec<_> = results
        .iter()
        .map(|found| (found.record.id.as_str(), found.score))
        .collect();
    assert_eq!(found, [("one", Some(0.9)), ("two", Some(0.4))]);
}

#[tokio::test]
async fn test_vector_search_uses_provider_options_and_declared_dimensions() {
    let embedder = FakeEmbedder::new();
    let store = FakeStore::new();
    let collection = store.records().with_embedder(embedder.clone());
    let wrong = EmbeddingOptions::new().dimensions(3);

    let search = Search::text("find this").embedding(task());
    drop(collection.search(search.clone()).await.unwrap());
    assert_eq!(embedder.options(), task().dimensions(2));
    assert_eq!(store.last_search().vector, Some([9.0_f32, 0.5].into()));

    let refused = collection
        .search(search.clone().embedding(wrong.clone()))
        .await;
    assert_error(
        refused,
        ErrorKind::InvalidValue,
        "must match its declared dimensions",
    );

    // With a ready vector nobody asks the client, so its options do not matter.
    let ready = Search::vector(VECTOR).embedding(wrong.clone());
    drop(collection.search(ready).await.unwrap());
    assert_eq!(store.last_search().vector, Some(VECTOR.into()));
    let both = Search::text("keyword terms")
        .with_vector([0.0_f32, 1.0])
        .embedding(wrong);
    drop(collection.search(both).await.unwrap());
    assert_eq!(store.last_search().text(), Some("keyword terms"));
    assert_eq!(store.last_search().vector, Some([0.0_f32, 1.0].into()));
    assert_eq!(embedder.call_count(), 1);

    let ready = Search::vector(VECTOR).embedding(task());
    drop(store.records().search(ready).await.unwrap());
    let refused = store.records().search(search).await;
    assert_error(
        refused,
        ErrorKind::InvalidValue,
        "requires an embedding generator",
    );
}

#[tokio::test]
async fn test_keyword_hybrid_search_uses_single_search_method() {
    let store = FakeStore::new();
    drop(
        store
            .records()
            .search(Search::text("words").hybrid())
            .await
            .unwrap(),
    );
    assert_eq!(store.last_search().mode, SearchMode::KeywordHybrid);
}

#[tokio::test]
async fn test_search_passes_values_to_provider_when_no_generator_is_configured() {
    let store = FakeStore::new();
    drop(
        store
            .records()
            .search(Search::text("vectorize this on the provider"))
            .await
            .unwrap(),
    );
    let request = store.last_search();
    assert_eq!(request.text(), Some("vectorize this on the provider"));
    assert_eq!(request.vector, None);
    // A sparse vector is a vector in the form of the store.
    let sparse = Vector::Other(json!({"indices": [4], "values": [0.5]}));
    drop(
        store
            .records()
            .search(Search::vector(sparse.clone()))
            .await
            .unwrap(),
    );
    assert_eq!(store.last_search().vector, Some(sparse));
}

#[tokio::test]
async fn test_search_rejects_dense_dimension_mismatches_before_dispatch() {
    let store = FakeStore::new();
    for vector in [&[][..], &[1.0_f32], &[1.0, 0.0, 0.0]] {
        for mode in [SearchMode::Vector, SearchMode::KeywordHybrid] {
            let search = Search::text("query").with_vector(vector).mode(mode);
            let length = vector.len();
            let message = format!("Query vector field 'vector' expects 2 dimensions; got {length}");
            let refused = store.records().search(search).await;
            assert_error(refused, ErrorKind::InvalidValue, &message);
        }
    }
    assert!(store.seen().searches.is_empty());
}

#[tokio::test]
async fn test_search_checks_dimensions_of_selected_vector_field() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 2),
        Field::vector("secondary", 3).stored_as("secondary_vector"),
    ];
    let store = FakeStore::of(Definition::new(fields).unwrap());
    let cases = [
        (None, "vector", 2),
        (Some("secondary"), "secondary", 3),
        (Some("secondary_vector"), "secondary", 3),
    ];
    for (selected, name, dimensions) in cases {
        let search = |length: usize| {
            let search = Search::vector(vec![1.0_f32; length]);
            match selected {
                Some(name) => search.vector_field(name),
                None => search,
            }
        };
        drop(store.records().search(search(dimensions)).await.unwrap());
        // The store gets the name of the field in the definition, whatever name the caller used.
        assert_eq!(store.last_search().vector_field.as_deref(), Some(name));
        let refused = store.records().search(search(dimensions + 1)).await;
        let message = format!(
            "Query vector field '{name}' expects {dimensions} dimensions; got {}",
            dimensions + 1
        );
        assert_error(refused, ErrorKind::InvalidValue, &message);
    }
    assert_eq!(store.seen().searches.len(), 3);
}

#[tokio::test]
async fn test_search_rejects_generated_dimension_mismatch() {
    let store = FakeStore::new();
    let embedder = FakeEmbedder::with(|_| Ok([[1.0_f32]].into_iter().collect()));
    let refused = store
        .records()
        .with_embedder(embedder)
        .search(Search::text("source"))
        .await;
    let message = "Query vector field 'vector' expects 2 dimensions; got 1";
    assert_error(refused, ErrorKind::InvalidValue, message);
    assert!(store.seen().searches.is_empty());
}

#[tokio::test]
async fn test_search_accepts_matching_dense_sequence_dimensions() {
    let store = FakeStore::new();
    // The store gets the kind of number of the field.
    for vector in [Vector::from([0.0_f64, 1.0]), Vector::from(vec![0_i64, 1])] {
        drop(
            store
                .records()
                .search(Search::vector(vector))
                .await
                .unwrap(),
        );
        assert_eq!(store.last_search().vector, Some([0.0_f32, 1.0].into()));
    }
}

#[tokio::test]
async fn test_search_leaves_binary_dimensions_to_connector() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 2).element(Element::Bit),
    ];
    let store = FakeStore::of(Definition::new(fields).unwrap());
    let vector = Vector::Bits(Bits::from_bytes(vec![1]));
    drop(
        store
            .records()
            .search(Search::vector(vector.clone()))
            .await
            .unwrap(),
    );
    assert_eq!(store.last_search().vector, Some(vector));
}

#[tokio::test]
async fn test_vector_search_validates_inputs_and_supported_type() {
    let store = FakeStore::new();
    let missing = Search::vector(VECTOR).vector_field("missing");
    let refused = store.records().search(missing).await;
    let message = "Vector field 'missing' was not found";
    assert_error(refused, ErrorKind::InvalidValue, message);
    let store = store.only_vector_search();
    let refused = store.records().search(Search::text("words").hybrid()).await;
    assert_error(refused, ErrorKind::Unsupported, "not supported");
}

#[tokio::test]
async fn test_core_preserves_connector_scores_without_interpreting_thresholds() {
    let metrics = [
        None,
        Some(Metric::Default),
        Some("provider.custom_distance".into()),
        Some(Metric::CosineSimilarity),
        Some(Metric::CosineDistance),
    ];
    for metric in metrics {
        for threshold in [0.0, 0.5] {
            let mut fields = vec![
                Field::key("id", FieldType::Text).stored_as("record_id"),
                Field::data("text", FieldType::Text).stored_as("body"),
            ];
            fields.extend(
                metric
                    .clone()
                    .map(|metric| Field::vector("vector", 2).metric(metric)),
            );
            let store = FakeStore::of(Definition::new(fields).unwrap());
            let scores = [
                ("low", Some(-0.2)),
                ("equal", Some(threshold)),
                ("high", Some(0.9)),
                ("scoreless", None),
            ];
            let results = scores.map(|(id, score)| Ok(SearchResult::new(stored(id, id), score)));
            store.seen().results = Some(results.into());
            let search = Search::text("query")
                .with_vector(VECTOR)
                .filter(Filter::eq("text", "the store reads this"))
                .score_threshold(threshold)
                .top(4)
                .skip(2);
            let found = store
                .records()
                .search(search)
                .await
                .unwrap()
                .collect()
                .await
                .unwrap();
            let found: Vec<_> = found
                .iter()
                .map(|found| (found.record.id.as_str(), found.score))
                .collect();
            assert_eq!(found, scores);
            let request = store.last_search();
            assert_eq!(request.score_threshold, Some(threshold));
            assert_eq!((request.top, request.skip), (4, 2));
            let filter = request.filter.unwrap();
            assert_eq!(
                field_of(&filter).test,
                Test::Eq("the store reads this".into())
            );
        }
    }
}

#[tokio::test]
async fn test_connector_can_enforce_provider_threshold_before_core_deserialization() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text),
        Field::vector("vector", 2).metric(Metric::EuclideanDistance),
    ];
    let definition = Definition::new(fields).unwrap();
    let collection: Collection<Record> =
        Collection::open(&InMemoryStore::new(), "records", definition).unwrap();
    collection.ensure_exists().await.unwrap();
    let records = [
        Record::with_vector("rejected", "far", &[1.0, 0.75]),
        Record::with_vector("accepted", "near", &[1.0, 0.25]),
    ];
    collection
        .upsert_with(&records, &UpsertOptions::keep_vectors())
        .await
        .unwrap();
    let search = Search::vector(VECTOR).score_threshold(0.5);
    let found = collection
        .search(search)
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    let found: Vec<_> = found
        .iter()
        .map(|found| (found.record.id.as_str(), found.score))
        .collect();
    assert_eq!(found, [("accepted", Some(0.25))]);
}

#[tokio::test]
async fn test_connector_can_reject_unsupported_threshold_execution() {
    let store = FakeStore::new();
    let message = "Connector does not support score thresholds.";
    store.fail(ErrorKind::Unsupported, message);
    let search = Search::vector(VECTOR).score_threshold(0.5);
    let refused = store.records().search(search).await;
    assert_error(refused, ErrorKind::Unsupported, message);
}

#[tokio::test]
async fn test_vector_search_wraps_embedding_failures() {
    let embedder = FakeEmbedder::failing("embedding unavailable");
    let collection = FakeStore::new().records().with_embedder(embedder);
    let failed = collection.search(Search::text("query")).await;
    assert_error(failed, ErrorKind::Integration, "embedding unavailable");
}

#[tokio::test]
async fn test_vector_search_passes_filter_to_connector() {
    let store = FakeStore::new();
    let filter = Filter::eq("text", "travel").and(Filter::ne("id", "ignored"));
    drop(
        store
            .records()
            .search(Search::text("query").filter(filter))
            .await
            .unwrap(),
    );
    let Some(Condition::And(parts)) = store.last_search().filter else {
        panic!("the filter is a group");
    };
    let [text, id] = &parts[..] else {
        panic!("the group has two parts");
    };
    // The store gets its own names.
    assert_eq!(field_of(text).storage_name(), "body");
    assert_eq!(field_of(text).test, Test::Eq("travel".into()));
    assert_eq!(field_of(id).storage_name(), "record_id");
    assert_eq!(field_of(id).test, Test::Ne("ignored".into()));
}

#[tokio::test]
async fn test_vector_search_rejects_invalid_or_unresolved_filters() {
    let store = FakeStore::new();
    let cases = [
        (
            Filter::eq("missing", "value"),
            "not part of the vector store definition",
        ),
        (
            Filter::eq("text", Param::new("text", ParamType::Text)),
            "must be resolved",
        ),
    ];
    for (filter, message) in cases {
        let refused = store
            .records()
            .search(Search::text("query").filter(filter))
            .await;
        assert_error(refused, ErrorKind::InvalidValue, message);
    }
    assert!(store.seen().searches.is_empty());
}

#[tokio::test]
async fn test_additional_search_validation_and_error_boundaries() {
    let store = FakeStore::new();
    let collection = store.records();
    let refused = collection.search(Search::vector(VECTOR).hybrid()).await;
    assert_error(refused, ErrorKind::InvalidValue, "Keyword-hybrid");
    let missing = Search::text("query").vector_field("missing");
    assert_error(
        collection.search(missing).await,
        ErrorKind::InvalidValue,
        "was not found",
    );

    store.fail(ErrorKind::Integration, "known search failure");
    let failed = collection.search(Search::text("query")).await;
    assert_eq!(failed.unwrap_err().message(), "known search failure");
    store.fail(ErrorKind::Other, "search failure");
    let failed = collection.search(Search::text("query")).await;
    assert_error(
        failed,
        ErrorKind::Integration,
        "Vector search failed: search failure",
    );
}

#[tokio::test]
async fn test_search_embedding_and_result_conversion_failures() {
    let search = || Search::text("query");
    let silent = FakeEmbedder::with(|_| Ok(Vec::<Vector>::new().into_iter().collect()));
    let failed = FakeStore::new()
        .records()
        .with_embedder(silent)
        .search(search())
        .await;
    let invalid = ErrorKind::IntegrationInvalidResponse;
    assert_error(failed, invalid, "returned 0 vectors");
    let text = FakeEmbedder::with(|_| Ok([Vector::source("invalid")].into_iter().collect()));
    let failed = FakeStore::new()
        .records()
        .with_embedder(text)
        .search(search())
        .await;
    assert_error(failed, ErrorKind::InvalidType, "unsupported vector type");

    let store = FakeStore::new();
    store.seen().results = Some(vec![Ok(SearchResult::new(StoredRecord::default(), 0.9))]);
    let results = store.records().search(search()).await.unwrap();
    assert_error(results.collect().await, invalid, "result conversion failed");

    let gone = Error::new(ErrorKind::Other, "stream disconnected");
    let first = Ok(SearchResult::new(stored("one", "hello"), 0.9));
    store.seen().results = Some(vec![first, Err(gone)]);
    let results = store.records().search(search()).await.unwrap();
    let message = "iteration failed: stream disconnected";
    assert_error(results.collect().await, ErrorKind::Integration, message);
}

#[tokio::test]
async fn test_scoreless_results_remain_when_threshold_cannot_be_applied() {
    let store = FakeStore::new();
    store.seen().results = Some(vec![Ok(SearchResult::new(stored("one", "hello"), None))]);
    let search = Search::vector(VECTOR).score_threshold(0.5);
    let found = store
        .records()
        .search(search)
        .await
        .unwrap()
        .collect()
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].score, None);
}
