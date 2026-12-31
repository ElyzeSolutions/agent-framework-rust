use agent_framework_core::AgentExt;
use agent_framework_core::types::{Content, ContentKind, Message, Role};
use agent_framework_testkit::{Logs, in_time};
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde_json::Value;

use crate::common::{FakeCopilot, run};

const IMAGE: &[u8] = b"\x89PNG\r\n\x1a\n-fake-image";

/// What Copilot gets for a message with these parts.
async fn sent(contents: Vec<Content>, is_streamed: bool) -> Value {
    let fake = FakeCopilot::usual();
    let agent = fake.agent();
    let message = Message::new(Role::USER, contents);
    in_time(run(agent.run(message), is_streamed)).await.unwrap();
    let sent = fake.sent("session.send").remove(0);
    sent["attachments"].clone()
}

async fn image_is_attached(is_streamed: bool) {
    let image = Content::data(IMAGE, "image/png");
    let text = Content::text("Describe this image");
    let attachments = sent(vec![text, image], is_streamed).await;
    let attachments = attachments.as_array().unwrap();
    assert_eq!(attachments.len(), 1);
    assert_eq!(attachments[0]["type"], "blob");
    assert_eq!(attachments[0]["mimeType"], "image/png");
    let data = attachments[0]["data"].as_str().unwrap();
    assert_eq!(BASE64_STANDARD.decode(data).unwrap(), IMAGE);
}

#[tokio::test]
async fn test_data_content_forwarded_as_blob_attachment() {
    image_is_attached(false).await;
}

#[tokio::test]
async fn test_data_content_forwarded_as_blob_attachment_streaming() {
    image_is_attached(true).await;
}

#[tokio::test]
async fn test_text_only_message_sends_no_attachments() {
    let text = Content::text("Just text, no attachments");
    assert_eq!(sent(vec![text], false).await, Value::Null);
}

#[tokio::test]
async fn test_prepare_attachments_skips_data_without_media_type() {
    let logs = Logs::start();
    let data = Content::data(b"payload", "");
    assert_eq!(sent(vec![data], false).await, Value::Null);
    let warnings = logs.warnings();
    assert!(warnings.iter().any(|text| text.contains("no media type")));
}

fn not_base64() -> Content {
    let content = Content::uri("data:text/plain,hello", None).unwrap();
    assert!(matches!(content.kind, ContentKind::Data(_)));
    content
}

#[tokio::test]
async fn test_non_base64_data_uri_is_skipped_not_raised() {
    let contents = vec![Content::text("hi"), not_base64()];
    assert_eq!(sent(contents, false).await, Value::Null);
}

#[tokio::test]
async fn test_prepare_attachments_skips_non_base64_data_uri() {
    let logs = Logs::start();
    let image = Content::data(IMAGE, "image/png");
    let attachments = sent(vec![not_base64(), image], false).await;
    assert_eq!(attachments.as_array().unwrap().len(), 1);
    let warnings = logs.warnings();
    let text = "unsupported data URI";
    assert!(warnings.iter().any(|warning| warning.contains(text)));
}
