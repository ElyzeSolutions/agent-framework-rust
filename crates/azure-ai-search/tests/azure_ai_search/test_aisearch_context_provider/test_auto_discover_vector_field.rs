//! The provider reads the index once to find its vector field.

use agent_framework_types::Message;
use agent_framework_vectors::testing::{Answer, FakeService};
use serde_json::{Value, json};

use crate::support::context::{ask, index_service, run_with, semantic};
use crate::support::{Embedder, rows};

fn index(vectorizers: &[Value]) -> Value {
    let fields = (1..).zip(vectorizers).map(|(number, _)| {
        json!({
            "name": format!("emb{number}"),
            "dimensions": 768 * number,
            "vectorSearchProfile": format!("profile{number}"),
        })
    });
    let profiles = (1..).zip(vectorizers).map(|(number, vectorizer)| {
        json!({ "name": format!("profile{number}"), "vectorizer": vectorizer })
    });
    json!({
        "fields": fields.collect::<Vec<_>>(),
        "vectorSearch": { "profiles": profiles.collect::<Vec<_>>() },
    })
}

/// Asks two times. It gives the vector query of the second search, and how often the index was read.
async fn twice(service: &FakeService, embedder: Option<Embedder>) -> (Option<Value>, usize) {
    let mut provider = semantic(service);
    if let Some(embedder) = embedder {
        provider = provider.embedder(embedder);
    }
    let provider = provider.build().unwrap();
    for _ in 0..2 {
        ask(&provider, "question").await;
    }
    let searches = service.find("POST", "/docs/search.post.search");
    assert_eq!(searches.len(), 2);
    let query = searches[1].body.get("vectorQueries").cloned();
    (query, service.find("GET", "indexes('test-index')").len())
}

#[tokio::test]
async fn test_skip_if_already_discovered() {
    let service = index_service(index(&[]), Vec::new());
    assert_eq!(twice(&service, None).await, (None, 1));
}

#[tokio::test]
async fn test_skip_if_vector_field_set() {
    let service = index_service(index(&[json!("v1")]), Vec::new());
    let provider = semantic(&service)
        .vector_field("my_field")
        .embedder(Embedder::new(&[1.0]))
        .build()
        .unwrap();
    ask(&provider, "question").await;
    let seen = service.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].body["vectorQueries"][0]["fields"], "my_field");
}

#[tokio::test]
async fn test_no_vector_fields_sets_flag() {
    let service = index_service(json!({ "fields": [{ "name": "content" }] }), Vec::new());
    assert_eq!(twice(&service, None).await, (None, 1));
}

#[tokio::test]
async fn test_single_vectorizable_field_discovered() {
    let service = index_service(index(&[json!("my-vectorizer")]), Vec::new());
    // The service makes the vector, also when the program could do it.
    let embedder = Embedder::new(&[1.0]);
    let (query, reads) = twice(&service, Some(embedder.clone())).await;
    let expected = json!([{ "kind": "text", "text": "question", "k": 5, "fields": "emb1" }]);
    assert_eq!((query, reads), (Some(expected), 1));
    assert_eq!(embedder.asked().len(), 0);
}

#[tokio::test]
async fn test_multiple_vectorizable_fields_warns() {
    let service = index_service(index(&[json!("v1"), json!("v2")]), Vec::new());
    assert_eq!(twice(&service, None).await, (None, 1));
}

#[tokio::test]
async fn test_single_vector_field_without_embedding_clears_field() {
    let service = index_service(index(&[Value::Null]), Vec::new());
    assert_eq!(twice(&service, None).await, (None, 1));
}

#[tokio::test]
async fn test_single_vector_field_with_embedding_function() {
    let service = index_service(index(&[Value::Null]), Vec::new());
    let (query, reads) = twice(&service, Some(Embedder::new(&[0.5, 1.0]))).await;
    let expected = json!([{ "kind": "vector", "vector": [0.5, 1.0], "k": 5, "fields": "emb1" }]);
    assert_eq!((query, reads), (Some(expected), 1));
}

#[tokio::test]
async fn test_multiple_vector_fields_no_vectorizable_warns() {
    let service = index_service(index(&[Value::Null, Value::Null]), Vec::new());
    let embedder = Embedder::new(&[1.0]);
    assert_eq!(twice(&service, Some(embedder)).await, (None, 1));
}

/// A run does not fail when the index cannot be read. A key that may not read it is not asked again; any other error can go away.
#[tokio::test]
async fn test_exception_falls_back_to_keyword_search() {
    for (status, reads) in [(403, 1), (500, 2)] {
        let service = FakeService::new(move |seen| {
            if seen.method == "GET" {
                Answer::Json(status, json!({ "error": { "message": "no" } }))
            } else {
                rows(&[json!({ "content": "text" })])
            }
        });
        assert_eq!(twice(&service, None).await, (None, reads));
        let provider = semantic(&service).build().unwrap();
        let input = vec![Message::user("question")];
        assert_eq!(run_with(&provider, input).await.unwrap().len(), 2);
    }
}
