//! Which fields the service fills with vectors itself.

use serde_json::{Value, json};

use crate::support::context::{ask, index_service, search_body, semantic};

/// The vector query in an index with one vector field of this profile, without an embedder.
async fn found(profile: Value, vector_search: Value) -> Option<Value> {
    let fields = json!([
        { "name": "embedding", "dimensions": 1536, "vectorSearchProfile": profile },
        { "name": "text", "vectorSearchProfile": "profile1" },
    ]);
    let index = json!({ "fields": fields, "vectorSearch": vector_search });
    let service = index_service(index, Vec::new());
    ask(&semantic(&service).build().unwrap(), "question").await;
    search_body(&service).get("vectorQueries").cloned()
}

fn profiles(vectorizer: &Value) -> Value {
    json!({ "profiles": [{ "name": "profile1", "algorithm": "a", "vectorizer": vectorizer }] })
}

#[tokio::test]
async fn test_finds_vectorizable_fields() {
    let query = found(json!("profile1"), profiles(&json!("my-vectorizer"))).await;
    let expected = json!([{ "kind": "text", "text": "question", "k": 5, "fields": "embedding" }]);
    assert_eq!(query, Some(expected));
}

#[tokio::test]
async fn test_returns_empty_when_no_vector_search() {
    assert_eq!(found(json!("profile1"), Value::Null).await, None);
}

#[tokio::test]
async fn test_returns_empty_when_no_profiles() {
    for profiles in [
        json!({}),
        json!({ "profiles": null }),
        json!({ "profiles": [] }),
    ] {
        assert_eq!(found(json!("profile1"), profiles).await, None);
    }
}

/// A field with a profile but without dimensions has no vectors.
#[tokio::test]
async fn test_field_not_in_vector_fields_excluded() {
    let fields = json!([{ "name": "other_field", "vectorSearchProfile": "profile1" }]);
    let index = json!({ "fields": fields, "vectorSearch": profiles(&json!("my-vectorizer")) });
    let service = index_service(index, Vec::new());
    ask(&semantic(&service).build().unwrap(), "question").await;
    assert_eq!(search_body(&service).get("vectorQueries"), None);
}

#[tokio::test]
async fn test_profile_without_vectorizer_not_included() {
    assert_eq!(found(json!("profile1"), profiles(&Value::Null)).await, None);
}

#[tokio::test]
async fn test_field_without_profile_name_excluded() {
    let profiles = profiles(&json!("my-vectorizer"));
    assert_eq!(found(Value::Null, profiles).await, None);
}
