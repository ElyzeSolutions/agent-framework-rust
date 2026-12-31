//! The messages of a run, for a knowledge base that plans its searches.

use agent_framework_azure_ai_search::RetrievalEffort;
use agent_framework_types::{Content, Message, Role};
use serde_json::{Value, json};

use crate::support::context::{
    agentic_preview, image, knowledge_service, pdf, retrieve_body, run_with, says,
};

/// The messages that the service gets. Null when the provider asks nothing.
async fn sent(input: Vec<Message>) -> Value {
    let service = knowledge_service(&[], json!({}));
    let provider = agentic_preview(&service).effort(RetrievalEffort::Low);
    run_with(&provider.build().unwrap(), input).await.unwrap();
    if service.seen().is_empty() {
        return Value::Null;
    }
    retrieve_body(&service)["messages"].clone()
}

async fn sent_contents(contents: Vec<Content>) -> Value {
    sent(vec![Message::new(Role::USER, contents)]).await
}

#[tokio::test]
async fn test_text_only_messages() {
    let expected = json!([
        { "role": "user", "content": [{ "type": "text", "text": "hello" }] },
        { "role": "assistant", "content": [{ "type": "text", "text": "world" }] },
    ]);
    let input = vec![Message::user("hello"), Message::assistant("world")];
    assert_eq!(sent(input).await, expected);
}

#[tokio::test]
async fn test_image_uri_content() {
    let sent = sent_contents(vec![image("https://example.com/photo.png")]).await;
    let content = json!([{ "type": "image", "image": { "url": "https://example.com/photo.png" } }]);
    assert_eq!(sent, json!([{ "role": "user", "content": content }]));
}

#[tokio::test]
async fn test_mixed_text_and_image_content() {
    let contents = vec![
        Content::text("describe this image"),
        image("https://example.com/img.jpg"),
    ];
    let sent = sent_contents(contents).await;
    assert_eq!(sent[0]["content"][0]["text"], "describe this image");
    assert_eq!(
        sent[0]["content"][1]["image"]["url"],
        "https://example.com/img.jpg"
    );
}

#[tokio::test]
async fn test_skips_non_text_non_image_content() {
    assert_eq!(
        sent_contents(vec![Content::error("oops")]).await,
        Value::Null
    );
    let sent = sent_contents(vec![Content::error("oops"), Content::text("text")]).await;
    assert_eq!(
        sent[0]["content"],
        json!([{ "type": "text", "text": "text" }])
    );
}

#[tokio::test]
async fn test_skips_empty_text() {
    assert_eq!(sent_contents(vec![Content::text("")]).await, Value::Null);
}

#[tokio::test]
async fn test_fallback_to_msg_text_when_no_contents() {
    let sent = sent(vec![Message::user("fallback text")]).await;
    assert_eq!(
        sent[0]["content"],
        json!([{ "type": "text", "text": "fallback text" }])
    );
}

#[tokio::test]
async fn test_data_uri_image() {
    let sent = sent_contents(vec![Content::data(b"\x89PNG", "image/png")]).await;
    assert_eq!(
        sent[0]["content"][0]["image"]["url"],
        "data:image/png;base64,iVBORw=="
    );
}

#[tokio::test]
async fn test_non_image_uri_skipped() {
    assert_eq!(sent(vec![says(Role::USER, pdf())]).await, Value::Null);
}
