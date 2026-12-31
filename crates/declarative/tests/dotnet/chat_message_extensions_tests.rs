//! Messages as values of the state: nothing gets lost on the way in and out.

use agent_framework_core::types::ContentKind;
use agent_framework_declarative::WorkflowFactory;
use serde_json::{Value as Json, json};

use crate::support::agents::Scripted;
use crate::support::flow::{Flow, Ran, after, run};

/// Copies this value of `messages` into a new conversation and reads it again.
async fn copied(messages: Json) -> Ran {
    let actions = json!([
        {"kind": "CopyConversationMessages", "conversationId": "Other", "messages": messages},
        {"kind": "RetrieveConversationMessages", "conversationId": "Other", "messages": "Local.All"},
    ]);
    run(actions).await
}

/// Role and text of each message.
async fn said(messages: Json) -> Vec<(String, String)> {
    let ran = copied(messages).await;
    let all = ran.get("Local.All").as_array().unwrap().iter();
    let text = |value: &Json| value.as_str().unwrap().to_owned();
    all.map(|one| (text(&one["role"]), text(&one["text"])))
        .collect()
}

fn pairs(all: &[(&str, &str)]) -> Vec<(String, String)> {
    let owned = |(role, text): &(&str, &str)| ((*role).to_owned(), (*text).to_owned());
    all.iter().map(owned).collect()
}

/// A message with each kind of content.
fn full() -> Json {
    json!({
        "kind": "AddConversationMessage",
        "message": "Local.Message",
        "conversationId": "First",
        "role": "User",
        "metadata": {"key1": "value1", "key2": "value2"},
        "content": [
            {"type": "Text", "value": "First part"},
            {"type": "Text", "value": "Second part"},
            {"type": "ImageUrl", "value": "https://example.com/image.jpg"},
            {"type": "ImageUrl", "value": "data:image/png;base64,iVBORw0KGgo="},
            {"type": "ImageFile", "value": "file-id-123"},
        ],
    })
}

#[tokio::test]
async fn round_trip_chat_message_as_record() {
    let ran = run(json!([
        full(),
        {"kind": "CopyConversationMessages", "conversationId": "Other", "messages": "=Local.Message"},
        {"kind": "RetrieveConversationMessages", "conversationId": "Other", "messages": "Local.All"},
    ]))
    .await;
    let message = ran.get("Local.Message");
    assert_eq!(ran.get("Local.All"), &json!([message]));
    assert_eq!(message["text"], "First part Second part");
    let metadata = json!({"key1": "value1", "key2": "value2"});
    assert_eq!(message["additional_properties"], metadata);
    assert_eq!(message["contents"].as_array().unwrap().len(), 5);
}

#[tokio::test]
async fn round_trip_chat_message_as_table() {
    let ran = run(json!([
        full(),
        full(),
        {"kind": "RetrieveConversationMessages", "conversationId": "First", "messages": "Local.First"},
        {"kind": "CopyConversationMessages", "conversationId": "Other", "messages": "=Local.First"},
        {"kind": "RetrieveConversationMessages", "conversationId": "Other", "messages": "Local.Other"},
    ]))
    .await;
    assert_eq!(ran.get("Local.First").as_array().unwrap().len(), 2);
    assert_eq!(ran.get("Local.First"), ran.get("Local.Other"));
}

/// The agent gets the parts themselves, not a text about them.
#[tokio::test]
async fn to_record_with_message_containing_hosted_file_content() {
    let agent = Scripted::saying("seen");
    let factory = WorkflowFactory::new().shared_agent("Eye", agent.shared());
    let call =
        json!({"kind": "InvokeAzureAgent", "agent": {"name": "Eye"}, "conversationId": "First"});
    let flow = Flow::with(factory, json!({"actions": [full(), call]}));
    flow.run(json!({})).await;
    let input = agent.requests().remove(0).input;
    let parts = input[0].contents.iter();
    let parts: Vec<_> = parts
        .map(|part| match &part.kind {
            ContentKind::Text(text) => text.text.clone(),
            ContentKind::Uri(media) | ContentKind::Data(media) => media.media_type.clone().unwrap(),
            ContentKind::HostedFile(file) => file.file_id.clone(),
            other => format!("{other:?}"),
        })
        .collect();
    let expected = [
        "First part",
        "Second part",
        "image/jpeg",
        "image/png",
        "file-id-123",
    ];
    assert_eq!(parts, expected);
}

#[tokio::test]
async fn to_chat_message_infers_media_type_from_stored_image_url() {
    for (path, media_type) in [
        ("image.JPG", "image/jpeg"),
        ("image.Jpeg?size=1.gif", "image/jpeg"),
        ("image.PNG", "image/png"),
        ("image.GIF", "image/gif"),
        ("image.WebP", "image/webp"),
        ("a.png/image", "image/*"),
    ] {
        let part = json!({"type": "ImageUrl", "value": format!("https://example.com/{path}")});
        let action = json!({"kind": "AddConversationMessage", "message": "Local.Message", "content": [part]});
        let ran = run(json!([action])).await;
        let got = &ran.get("Local.Message")["contents"][0]["media_type"];
        assert_eq!(got, media_type, "{path}");
    }
}

#[tokio::test]
async fn to_chat_messages_with_string_data_value() {
    let expected = pairs(&[("user", "Test message")]);
    assert_eq!(said(json!("Test message")).await, expected);
}

#[tokio::test]
async fn to_chat_messages_with_record_data_value() {
    let message = json!({"role": "Assistant", "content": [{"type": "Text", "value": "Hi"}]});
    assert_eq!(said(message).await, pairs(&[("assistant", "Hi")]));
}

#[tokio::test]
async fn to_chat_messages_with_blank_data_value() {
    assert_eq!(said(json!("=Blank()")).await, pairs(&[]));
    assert_eq!(said(json!([])).await, pairs(&[]));
}

#[tokio::test]
async fn to_chat_messages_from_table_data_value_with_strings() {
    let expected = pairs(&[("user", "Message 1"), ("user", "Message 2")]);
    assert_eq!(said(json!(["Message 1", "Message 2"])).await, expected);
}

/// A formula wraps a value into a row with the one field `Value`.
#[tokio::test]
async fn to_chat_messages_from_table_data_value_with_single_column_records() {
    let inner = json!({"role": "User", "text": "Hi"});
    let expected = pairs(&[("user", "Hi")]);
    assert_eq!(said(json!([{"Value": inner}])).await, expected);
    assert_eq!(said(json!("=[\"Hi\"]")).await, expected);
}

#[tokio::test]
async fn to_chat_message_with_implied_role() {
    let expected = pairs(&[("user", "Test")]);
    assert_eq!(said(json!({"role": "", "text": "Test"})).await, expected);
    assert_eq!(said(json!({"text": "Test"})).await, expected);
}

/// .NET drops such a value. Here it is an error, because a message would be missing.
#[tokio::test]
async fn to_chat_message_from_unsupported_value() {
    for value in [json!("=42"), json!([true])] {
        let copy = json!({"kind": "CopyConversationMessages", "messages": value});
        let error = Flow::of(after(json!({}), json!([copy])));
        let error = error.try_run(json!({})).await.err().unwrap().to_string();
        assert!(error.contains("must be a text or a record"), "{error}");
    }
}
