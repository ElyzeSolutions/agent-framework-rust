//! The search in an index.

use agent_framework_types::Message;
use serde_json::{Value, json};

use crate::support::Embedder;
use crate::support::context::{ask, documents, index_service, search_body, semantic};

fn vectorizable() -> Value {
    json!({
        "fields": [{ "name": "embedding", "dimensions": 3, "vectorSearchProfile": "p" }],
        "vectorSearch": { "profiles": [{ "name": "p", "vectorizer": "v" }] },
    })
}

#[tokio::test]
async fn test_basic_keyword_search() {
    let service = documents(vec![json!({ "id": "d1", "content": "result text" })]);
    let found = ask(&semantic(&service).build().unwrap(), "test query").await;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].text(), "[Source: d1] result text");
    assert_eq!(
        search_body(&service),
        json!({ "search": "test query", "top": 5 })
    );
}

#[tokio::test]
async fn test_vectorizable_text_query() {
    let result = json!({ "id": "d1", "content": "vector result" });
    let service = index_service(vectorizable(), vec![result]);
    let found = ask(&semantic(&service).build().unwrap(), "vector query").await;
    assert_eq!(found.len(), 1);
    let query = json!({ "kind": "text", "text": "vector query", "k": 5, "fields": "embedding" });
    assert_eq!(search_body(&service)["vectorQueries"], json!([query]));
}

#[tokio::test]
async fn test_vectorized_query_with_embedding_function() {
    let service = documents(vec![json!({ "id": "d1", "content": "embed result" })]);
    let embedder = Embedder::new(&[0.5, 0.25, 1.0]);
    let provider = semantic(&service)
        .vector_field("embedding")
        .embedder(embedder.clone())
        .build()
        .unwrap();
    assert_eq!(ask(&provider, "embed query").await.len(), 1);
    let query =
        json!({ "kind": "vector", "vector": [0.5, 0.25, 1.0], "k": 5, "fields": "embedding" });
    assert_eq!(search_body(&service)["vectorQueries"], json!([query]));
    assert_eq!(embedder.asked(), [("embed query".to_owned(), None)]);
}

#[tokio::test]
async fn test_semantic_configuration_params() {
    let service = documents(vec![json!({ "id": "d1", "content": "semantic result" })]);
    let provider = semantic(&service).semantic_configuration("my-semantic-config");
    ask(&provider.build().unwrap(), "sem query").await;
    let expected = json!({
        "search": "sem query",
        "top": 5,
        "queryType": "semantic",
        "semanticConfiguration": "my-semantic-config",
        "captions": "extractive",
    });
    assert_eq!(search_body(&service), expected);
}

/// The ranker needs more documents than the caller wants.
#[tokio::test]
async fn test_vector_k_with_semantic_config() {
    for (top, neighbors) in [(3, 50), (60, 60)] {
        let service = index_service(vectorizable(), Vec::new());
        let provider = semantic(&service).semantic_configuration("sc").top(top);
        ask(&provider.build().unwrap(), "query").await;
        let body = search_body(&service);
        assert_eq!(body["vectorQueries"][0]["k"], neighbors);
        assert_eq!(body["top"], top);
    }
}

#[tokio::test]
async fn test_empty_results_returns_empty_list() {
    let service = documents(Vec::new());
    let found = ask(&semantic(&service).build().unwrap(), "query").await;
    assert_eq!(found, [] as [Message; 0]);
}

#[tokio::test]
async fn test_doc_without_text_excluded() {
    let service = documents(vec![json!({ "id": "d1", "@search.score": 0.9 })]);
    let found = ask(&semantic(&service).build().unwrap(), "query").await;
    assert_eq!(found, [] as [Message; 0]);
}
