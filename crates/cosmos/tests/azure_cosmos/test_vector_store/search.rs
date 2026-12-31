//! Vector search.

use agent_framework_core::types::ErrorKind;
use agent_framework_vectors::{Definition, Filter, IndexKind, Metric, Search};
use serde_json::{Value, json};

use crate::support::vectors::{
    collection, collection_of, definition_with, find, last, map, record, values, vector,
    without_vector, write,
};
use crate::support::{Seen, Trouble};

fn metric(metric: Metric) -> Definition {
    definition_with(3, |field| field.metric(metric)).unwrap()
}

fn index(kind: IndexKind) -> Definition {
    definition_with(3, |field| field.index(kind)).unwrap()
}

#[tokio::test]
async fn test_cosine_search_query_threshold_filter_order_and_metadata() {
    let (fake, table) = collection().await;
    let one = record("one", json!({ "vector": [0.75, 0.661_437_8, 0.0] }));
    let far = record("far", json!({ "vector": [0.6, 0.8, 0.0] }));
    write(&table, &[far, one.clone()]).await;
    let search = vector()
        .filter(Filter::gte("count", 1))
        .score_threshold(0.7)
        .top(2);
    let results = table.search(search).await.unwrap();
    let expected = map(json!({
        "score_kind": "cosine_similarity",
        "score_direction": "higher_is_better",
        "request_charge": 3.5,
        "activity_id": "activity",
        "has_more_results": false,
    }));
    assert_eq!(results.metadata, expected);
    let found = results.collect().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].record, without_vector(one));
    assert!((found[0].score.unwrap() - 0.75).abs() < 1e-6);
    let seen = last(&fake);
    let query = seen.query();
    assert!(query.starts_with("SELECT TOP @top VALUE"), "{query}");
    let filter = r#"WHERE ((IS_DEFINED(c["count"]) AND NOT IS_NULL(c["count"]) AND c["count"] >= @filter_0) AND VectorDistance(c["embedding"], @vector) >= @threshold_"#;
    assert!(query.contains(filter), "{query}");
    let end = r#" ORDER BY VectorDistance(c["embedding"], @vector)"#;
    assert!(query.ends_with(end), "{query}");
    assert!(!query.contains(" OFFSET "), "{query}");
    let expected = [json!([1.0, 0.0, 0.0]), json!(1), json!(0.7), json!(2)];
    assert_eq!(values(&seen), expected);
}

#[tokio::test]
async fn test_euclidean_search_uses_bounded_top_and_lazily_skips() {
    let (fake, table) = collection_of(metric(Metric::EuclideanDistance)).await;
    let kept = record("kept", json!({ "vector": [1.25, 0.0, 0.0] }));
    write(&table, &[kept.clone(), record("skipped", json!({}))]).await;
    let results = table.search(vector().top(2).skip(1)).await.unwrap();
    assert_eq!(results.metadata["score_kind"], "euclidean_distance");
    assert_eq!(results.metadata["score_direction"], "lower_is_better");
    let found = results.collect().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].record, without_vector(kept));
    assert_eq!(found[0].score, Some(0.25));
    let seen = last(&fake);
    let query = seen.query();
    assert!(query.starts_with("SELECT TOP @top VALUE"), "{query}");
    assert!(!query.contains("@threshold_") && !query.contains("OFFSET"));
    let parameters = seen.body["parameters"].as_array().unwrap();
    assert!(parameters.contains(&json!({ "name": "@top", "value": 3 })));
}

#[tokio::test]
async fn test_euclidean_threshold_rejected_before_io() {
    let (fake, table) = collection_of(metric(Metric::EuclideanDistance)).await;
    let error = find(&table, vector().score_threshold(0.5)).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("Omit score_threshold"), "{error}");
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_similarity_threshold_is_inclusive_and_parameterized() {
    for (kind, near) in [
        (Metric::CosineSimilarity, [1.0, 1.0, 1.0]),
        (Metric::DotProduct, [0.5, 0.0, 0.0]),
    ] {
        let (fake, table) = collection_of(metric(kind)).await;
        write(&table, &[record("one", json!({ "vector": near }))]).await;
        let found = find(&table, vector()).await.unwrap();
        let score = found[0].score.unwrap();
        let found = find(&table, vector().score_threshold(score)).await;
        assert_eq!(found.unwrap()[0].score, Some(score));
        let seen = last(&fake);
        assert!(seen.query().contains(" >= @threshold_1"));
        let parameters = seen.body["parameters"].as_array().unwrap();
        assert!(parameters.contains(&json!({ "name": "@threshold_1", "value": score })));
    }
}

/// The service must get the options in the order of the function: the vector, the exact search, the other options.
#[tokio::test]
async fn test_search_options_are_validated_and_parameterized() {
    let (fake, table) = collection_of(index(IndexKind::DiskAnn)).await;
    let search = vector()
        .provider_option("search_list_size_multiplier", 10)
        .provider_option("quantized_vector_list_multiplier", 5)
        .provider_option("filter_priority", 0.5)
        .provider_option("brute_force", true);
    assert_eq!(find(&table, search).await.unwrap().len(), 0);
    let seen = last(&fake);
    let query = seen.query();
    assert!(!query.contains("searchListSizeMultiplier"), "{query}");
    let distance = r#"VectorDistance(c["embedding"], @vector, @brute_force_1, @vector_options_2)"#;
    assert_eq!(query.matches(distance).count(), 2, "{query}");
    let expected = json!({
        "searchListSizeMultiplier": 10,
        "quantizedVectorListMultiplier": 5,
        "filterPriority": 0.5,
    });
    assert_eq!(values(&seen)[1..3], [json!(true), expected]);
}

#[tokio::test]
async fn test_invalid_search_options() {
    let (fake, table) = collection_of(index(IndexKind::DiskAnn)).await;
    for (name, value, expected) in [
        ("unknown", json!(1), "unknown field"),
        ("brute_force", json!(1), "expected a boolean"),
        ("search_list_size_multiplier", json!(0), "positive"),
        ("filter_priority", json!(2), "between 0 and 1"),
    ] {
        let search = vector().provider_option(name, value);
        let error = find(&table, search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(expected), "{error}");
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_flat_index_rejects_approximate_search_options() {
    let (_, table) = collection_of(index(IndexKind::Flat)).await;
    let search = vector().provider_option("quantized_vector_list_multiplier", 2);
    let error = find(&table, search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("flat"), "{error}");
}

#[tokio::test]
async fn test_search_rejects_server_vectorization_and_invalid_score() {
    let (fake, table) = collection().await;
    let error = find(&table, Search::text("text")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("embedding"), "{error}");
    for search in [
        vector().score_threshold(f64::INFINITY),
        vector().keyword_field("text"),
    ] {
        let error = find(&table, search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{error}");
    }
    assert_eq!(fake.seen().len(), 0);
    let row = |row: Value| json!({ "Documents": [row] });
    for (answer, expected) in [
        (row(json!({ "record": {}, "score": true })), "invalid score"),
        (
            row(json!({ "record": 1, "score": 0.5 })),
            "record projection",
        ),
    ] {
        fake.trouble(Seen::is_query, Trouble::Answer(answer));
        let error = find(&table, vector()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains(expected), "{error}");
    }
}

#[tokio::test]
async fn test_metadata_hook_is_bounded_and_rejects_bad_charge() {
    let (fake, table) = collection().await;
    fake.set_charge("bad");
    let error = table.search(vector()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.message().contains("request-charge"), "{error}");
    let records: Vec<_> = (0..3)
        .map(|number| record(&number.to_string(), json!({})))
        .collect();
    write(&table, &records).await;
    fake.set_charge("1.5");
    fake.set_page(1);
    let results = table.search(vector().top(3)).await.unwrap();
    // Three pages, and nothing of how the service finds the next one.
    assert_eq!(results.metadata["request_charge"], 4.5);
    assert_eq!(results.metadata.len(), 5);
}
