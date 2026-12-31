//! Which fields of an index have vectors.

use serde_json::{Value, json};

use crate::support::Embedder;
use crate::support::context::{ask, index_service, search_body, semantic};

/// The vector field of the search in an index with these fields.
async fn found(fields: Value) -> Option<String> {
    let service = index_service(json!({ "fields": fields }), Vec::new());
    let provider = semantic(&service).embedder(Embedder::new(&[1.0, 0.0]));
    ask(&provider.build().unwrap(), "question").await;
    let body = search_body(&service);
    let query = body.get("vectorQueries")?;
    Some(query[0]["fields"].as_str().unwrap().to_owned())
}

#[tokio::test]
async fn test_finds_fields_with_dimensions() {
    let fields = json!([
        { "name": "embedding", "dimensions": 1536 },
        { "name": "content", "dimensions": null },
        { "name": "title", "dimensions": 0 },
    ]);
    assert_eq!(found(fields).await.as_deref(), Some("embedding"));
}

#[tokio::test]
async fn test_returns_empty_for_no_vector_fields() {
    let fields = json!([{ "name": "content" }, { "name": "title", "dimensions": 0 }]);
    assert_eq!(found(fields).await, None);
}

/// Nobody can say which one of two fields fits.
#[tokio::test]
async fn test_multiple_vector_fields() {
    let fields = json!([
        { "name": "emb1", "dimensions": 768 },
        { "name": "emb2", "dimensions": 1536 },
    ]);
    assert_eq!(found(fields).await, None);
}
