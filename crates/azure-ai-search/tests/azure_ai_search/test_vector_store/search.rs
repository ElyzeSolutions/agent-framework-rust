//! The request of a search.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::{Filter, Search};
use serde_json::json;

use crate::support::{collection, find, last, open, service, store, vector, vector_options};

#[tokio::test]
async fn test_query_float_contract_independent_of_stored_edm() {
    for edm in ["SByte", "Int16", "Half"] {
        let service = service();
        let options = json!({ "type": format!("Collection(Edm.{edm})") });
        let table = open(&store(&service), vector_options(options).unwrap()).unwrap();
        let search = Search::vector([100_000.5_f32, -100_000.5, 0.0]);
        find(&table, search).await.unwrap();
        let query = last(&service)["vectorQueries"][0].clone();
        assert_eq!(query["vector"], json!([100_000.5, -100_000.5, 0.0]));
        assert_eq!(query["kind"], "vector");
        find(&table, Search::text("provider-vectorized text"))
            .await
            .unwrap();
        let query = last(&service)["vectorQueries"][0].clone();
        assert_eq!(query["kind"], "text");
        assert_eq!(query["text"], "provider-vectorized text");
    }
}

#[tokio::test]
async fn test_search_projection_score_and_native_paging() {
    let (service, table) = collection();
    let search = vector().top(2).skip(3).filter(Filter::eq("price", 3));
    let results = table.search(search).await.unwrap();
    assert_eq!(results.metadata["score_kind"], "search_score");
    let found = results.collect().await.unwrap();
    assert_eq!(found[0].score, Some(0.9));
    assert_eq!(found[0].record.get("vector"), None);
    let request = last(&service);
    assert_eq!(request["vectorQueries"][0]["k"], 5);
    assert_eq!(request["vectorQueries"][0]["fields"], "embedding");
    assert_eq!((&request["top"], &request["skip"]), (&json!(2), &json!(3)));
    assert_eq!(request["vectorFilterMode"], "preFilter");
    assert_eq!(request["filter"], "price eq 3");
    assert_eq!(request.get("search"), None);
}

#[tokio::test]
async fn test_hybrid_and_integrated_vectorization() {
    let (service, table) = collection();
    let search = Search::text("find cats")
        .hybrid()
        .keyword_field("body")
        .vector_field("other")
        .provider_option("weight", 2)
        .provider_option("exhaustive", true);
    let results = table.search(search).await.unwrap();
    assert_eq!(results.metadata["score_kind"], "rrf");
    let request = last(&service);
    let query = &request["vectorQueries"][0];
    assert_eq!(query["kind"], "text");
    assert_eq!(query["fields"], "other");
    assert_eq!(query["text"], "find cats");
    assert_eq!(query["weight"].as_f64(), Some(2.0));
    assert_eq!(query["exhaustive"], true);
    assert_eq!(request["search"], "find cats");
    assert_eq!(request["searchFields"], "content");
}

#[tokio::test]
async fn test_hybrid_score_threshold_always_rejected() {
    let (service, table) = collection();
    let search = Search::text("text").with_vector([1.0_f32, 0.0, 0.0]);
    let error = find(&table, search.hybrid().score_threshold(0.3)).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    assert!(error.message().contains("pure-vector"), "{error}");
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_real_sdk_serializes_vector_query_without_network() {
    let (service, table) = collection();
    let search = vector()
        .filter(Filter::eq("body", "O'Brien"))
        .top(2)
        .skip(1)
        .provider_option("weight", 2);
    find(&table, search).await.unwrap();
    let seen = service.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].line(),
        "POST indexes('test-index')/docs/search.post.search"
    );
    assert_eq!(seen[0].param("api-version"), Some("2026-04-01"));
    let expected = json!({
        "filter": "content eq 'O''Brien'",
        "select": "doc_id,content,price,active,tags",
        "skip": 1,
        "top": 2,
        "vectorFilterMode": "preFilter",
        "vectorQueries": [{
            "kind": "vector",
            "fields": "embedding",
            "k": 3,
            "vector": [1.0, 0.0, 0.0],
            "weight": 2.0,
        }],
    });
    assert_eq!(seen[0].body, expected);
}
