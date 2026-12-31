//! What the model gets for a document.

use agent_framework_core::types::Content;
use serde_json::{Value, json};

use super::support::{blob, read, server, skill, text};

/// The contents for this answer of the server.
async fn contents(answer: Value) -> Vec<Content> {
    let fake = server([("skill://unit-converter/file", answer)]);
    read(&skill(fake.server()), "file").await.unwrap()
}

#[tokio::test]
async fn test_read_text_content() {
    let contents = contents(text("hello world")).await;
    assert_eq!(contents, [Content::text("hello world")]);
}

#[tokio::test]
async fn test_read_binary_content() {
    let contents = contents(blob(&[1, 2, 3, 4], "application/octet-stream")).await;
    let expected = Content::data([1, 2, 3, 4], "application/octet-stream");
    assert_eq!(contents, [expected]);
}

#[tokio::test]
async fn test_read_empty_returns_none() {
    assert_eq!(contents(json!({"contents": []})).await, []);
}

#[tokio::test]
async fn test_read_multiple_text_contents_joined() {
    let contents = contents(json!({"contents": [
        {"uri": "skill://a", "text": "line1", "mimeType": "text/plain"},
        {"uri": "skill://b", "text": "line2", "mimeType": "text/plain"},
    ]}))
    .await;
    assert_eq!(contents, [Content::text("line1\nline2")]);
}

#[tokio::test]
async fn test_binary_takes_precedence_over_text() {
    let mut answer = text("text");
    let mut other = blob(&[0xFF, 0xFE], "application/octet-stream");
    let parts = answer["contents"].as_array_mut().unwrap();
    parts.append(other["contents"].as_array_mut().unwrap());
    let expected = Content::data([0xFF, 0xFE], "application/octet-stream");
    assert_eq!(contents(answer).await, [expected]);
}
