//! The text of a document, with its source.

use agent_framework_types::Message;
use serde_json::{Value, json};

use crate::support::context::{ask, documents, semantic};

/// What the model gets for this document. Empty: nothing.
async fn text(document: Value) -> String {
    let service = documents(vec![document]);
    let found = ask(&semantic(&service).build().unwrap(), "query").await;
    found.first().map_or_else(String::new, Message::text)
}

#[tokio::test]
async fn test_content_field_extracted() {
    let document = json!({ "id": "d1", "content": "Hello world" });
    assert_eq!(text(document).await, "[Source: d1] Hello world");
}

#[tokio::test]
async fn test_text_field_extracted() {
    let document = json!({ "id": "d1", "text": "Some text" });
    assert_eq!(text(document).await, "[Source: d1] Some text");
}

#[tokio::test]
async fn test_description_field_extracted() {
    let document = json!({ "id": "d1", "description": "A description" });
    assert_eq!(text(document).await, "[Source: d1] A description");
}

#[tokio::test]
async fn test_body_field_extracted() {
    let document = json!({ "id": "d1", "body": "Body content" });
    assert_eq!(text(document).await, "[Source: d1] Body content");
}

#[tokio::test]
async fn test_chunk_field_extracted() {
    let document = json!({ "id": "d1", "chunk": "Chunk data" });
    assert_eq!(text(document).await, "[Source: d1] Chunk data");
}

#[tokio::test]
async fn test_content_field_priority() {
    let document = json!({
        "id": "d1", "content": "Primary", "text": "Secondary", "description": "Tertiary",
    });
    assert_eq!(text(document).await, "[Source: d1] Primary");
    let document = json!({ "id": "d1", "content": "", "text": "Secondary" });
    assert_eq!(text(document).await, "[Source: d1] Secondary");
}

#[tokio::test]
async fn test_fallback_to_string_fields() {
    let document = json!({
        "title": "My Title", "summary": "My Summary", "id": "d1", "@search.score": "skip-meta",
    });
    let text = text(document).await;
    let parts = text.strip_prefix("[Source: d1] ").unwrap();
    let mut parts: Vec<_> = parts.split(" | ").collect();
    parts.sort_unstable();
    assert_eq!(parts, ["summary: My Summary", "title: My Title"]);
}

#[tokio::test]
async fn test_empty_doc_returns_empty() {
    assert_eq!(text(json!({})).await, "");
}

#[tokio::test]
async fn test_no_doc_id_returns_text_only() {
    assert_eq!(text(json!({ "content": "Hello" })).await, "Hello");
}

#[tokio::test]
async fn test_search_id_fallback() {
    let document = json!({ "content": "data", "@search.id": "alt-id" });
    assert_eq!(text(document).await, "[Source: alt-id] data");
}

#[tokio::test]
async fn test_only_id_and_metadata_returns_empty() {
    assert_eq!(text(json!({ "id": "d1", "@search.score": 0.9 })).await, "");
}

#[tokio::test]
async fn test_non_string_values_excluded_from_fallback() {
    let document = json!({ "id": "d1", "count": 42, "tags": ["a", "b"] });
    assert_eq!(text(document).await, "");
}
