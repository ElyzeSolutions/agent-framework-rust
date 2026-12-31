//! The pipeline of a search.

use agent_framework_types::{ErrorKind, JsonMap, Result};
use agent_framework_vectors::{Filter, Search, SearchResult};
use mongodb::bson::{Bson, Document, doc};
use serde_json::json;

use crate::fixtures::{Table, last, ready};
use crate::support::{Fake, Trouble};

fn search() -> Search {
    Search::vector([1.0, 0.0, 0.0])
}

async fn find(table: &Table, search: Search) -> Result<Vec<SearchResult<JsonMap>>> {
    table.search(search).await?.collect().await
}

/// The stages of the last search.
fn pipeline(fake: &Fake) -> Vec<Document> {
    let command = last(fake, "aggregate");
    let stages = command.get_array("pipeline").unwrap().iter();
    stages
        .map(|stage| stage.as_document().unwrap().clone())
        .collect()
}

/// The first stage of this search.
async fn sent(search: Search) -> Document {
    let (fake, table) = ready().await;
    find(&table, search).await.unwrap();
    let first = pipeline(&fake).remove(0);
    first.get_document("$vectorSearch").unwrap().clone()
}

#[tokio::test]
async fn test_search_ann_default_pipeline_and_threshold_order() {
    let (fake, table) = ready().await;
    let search = search().filter(Filter::eq("integer", 1)).top(3).skip(2);
    let results = find(&table, search.score_threshold(0.75)).await.unwrap();
    assert_eq!(results.len(), 0);
    let pipeline = pipeline(&fake);
    let first = doc! {
        "$vectorSearch": {
            "index": "text_vector_index",
            "path": "dense_text",
            "queryVector": [1.0, 0.0, 0.0],
            "limit": 5_i64,
            "numCandidates": 100_i64,
            "filter": { "integer": { "$eq": 1_i64 } },
        }
    };
    assert_eq!(pipeline[0], first);
    let names = pipeline.iter().flat_map(|stage| stage.keys());
    let names: Vec<_> = names.map(String::as_str).collect();
    let expected = [
        "$vectorSearch",
        "$set",
        "$match",
        "$skip",
        "$limit",
        "$project",
    ];
    assert_eq!(names, expected);
}

#[tokio::test]
async fn test_search_exact_omits_num_candidates() {
    let search = search().top(3).skip(1).provider_option("exact", true);
    let sent = sent(search).await;
    assert!(sent.get_bool("exact").unwrap());
    assert!(!sent.contains_key("numCandidates"));
}

#[tokio::test]
async fn test_search_explicit_max_num_candidates() {
    let search = search().top(501).provider_option("num_candidates", 10_000);
    let sent = sent(search).await;
    assert_eq!(sent.get_i64("limit").unwrap(), 501);
    assert_eq!(sent.get_i64("numCandidates").unwrap(), 10_000);
}

#[tokio::test]
async fn test_search_default_num_candidates_is_capped() {
    let sent = sent(search().top(501)).await;
    assert_eq!(sent.get_i64("limit").unwrap(), 501);
    assert_eq!(sent.get_i64("numCandidates").unwrap(), 10_000);
}

#[tokio::test]
async fn test_search_exact_allows_large_representable_window() {
    let window = 1_usize << 55;
    let search = search().top(window).provider_option("exact", true);
    let sent = sent(search).await;
    assert_eq!(sent.get_i64("limit").unwrap(), 1 << 55);
    assert!(sent.get_bool("exact").unwrap());
    assert!(!sent.contains_key("numCandidates"));
}

/// Null is the same as no option in Rust, so the two cases with null are not here.
#[tokio::test]
async fn test_search_window_validation_before_aggregation() {
    let (fake, table) = ready().await;
    for (top, skip, options, message) in [
        (
            3,
            0,
            json!({ "exact": true, "num_candidates": 60 }),
            "cannot be supplied",
        ),
        (
            3,
            2,
            json!({ "num_candidates": 4 }),
            "greater than or equal",
        ),
        (3, 0, json!({ "num_candidates": 0 }), "between 1 and 10000"),
        (
            3,
            0,
            json!({ "num_candidates": 10_001 }),
            "between 1 and 10000",
        ),
        (10_001, 0, json!({}), "at most 10000"),
        (
            usize::MAX >> 1,
            1,
            json!({ "exact": true }),
            "64 bits with a sign",
        ),
    ] {
        let mut search = search().top(top).skip(skip);
        for (name, value) in options.as_object().unwrap() {
            search = search.provider_option(name, value.clone());
        }
        let error = find(&table, search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.to_string().contains(message), "{error}");
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn test_search_result_score_and_record() {
    let (fake, table) = ready().await;
    let answer = |score: Bson| {
        let found = doc! {
            "_id": 1,
            "body": "hello",
            "number": 1.0,
            "integer": 1,
            "flag": true,
            "tags": [],
            "__af_vector_search_score": score,
        };
        let cursor = doc! { "id": 0_i64, "ns": "vectors.test", "firstBatch": [found] };
        Trouble::Answer(doc! { "ok": 1, "cursor": cursor })
    };
    fake.trouble("aggregate", answer(Bson::Double(0.9)));
    let found = find(&table, search()).await.unwrap();
    assert_eq!(found[0].score, Some(0.9));
    let expected = json!({
        "id": 1, "text": "hello", "number": 1.0, "integer": 1, "flag": true, "tags": [],
    });
    assert_eq!(json!(found[0].record), expected);
    fake.trouble("aggregate", answer(Bson::Double(f64::NAN)));
    let error = find(&table, search()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
}
