//! Python: `devui/tests/devui/test_conversations.py`.

use agent_framework_core::types::{Content, JsonMap, Message, Role, get_property};
use agent_framework_devui::conversation::{Conversation, Conversations, Order};
use agent_framework_workflows::{CheckpointStorage as _, WorkflowCheckpoint};
use serde_json::{Value, json};

use crate::helpers::tool_message;

fn facts(value: &Value) -> JsonMap {
    value.as_object().unwrap().clone()
}

fn one() -> (Conversations, Conversation) {
    let all = Conversations::new();
    let conversation = all.create(facts(&json!({ "agent_id": "test_agent" })), None);
    (all, conversation)
}

/// Adds items and gives them as the caller sees them, and then as the list has them.
async fn add((all, conversation): &(Conversations, Conversation), items: Value) -> [Vec<Value>; 2] {
    let items = items.as_array().unwrap();
    let added = all.add_items(conversation.id(), items).await;
    let added = added.unwrap();
    let listed = conversation.items(100, None, Order::Ascending).await;
    let listed = listed.unwrap();
    assert!(!listed.has_more);
    [added, listed.items]
}

#[test]
fn test_create_conversation() {
    let json = one().1.to_json();
    assert!(json["id"].as_str().unwrap().starts_with("conv_"));
    assert_eq!(json["object"], "conversation");
    assert_eq!(json["metadata"], json!({ "agent_id": "test_agent" }));
}

#[test]
fn test_get_conversation() {
    let (all, created) = one();
    let found = all.get(created.id()).unwrap();
    assert_eq!(found.to_json(), created.to_json());
}

#[test]
fn test_get_conversation_not_found() {
    assert!(one().0.get("conv_nonexistent").is_none());
}

#[test]
fn test_update_conversation() {
    let (all, created) = one();
    let new = json!({ "agent_id": "new_agent", "session_id": "sess_123" });
    let updated = all.update(created.id(), facts(&new)).unwrap();
    assert_eq!(updated.id(), created.id());
    assert_eq!(updated.to_json()["metadata"], new);
}

#[test]
fn test_delete_conversation() {
    let (all, created) = one();
    let gone = all.delete(created.id()).unwrap();
    let expected = json!({ "id": created.id(), "object": "conversation.deleted", "deleted": true });
    assert_eq!(gone, expected);
    assert!(all.get(created.id()).is_none());
}

#[test]
fn test_get_session() {
    let (all, created) = one();
    let session = all.get(created.id()).unwrap();
    assert_eq!(session.session().id(), created.id());
}

#[test]
fn test_get_session_not_found() {
    let found = one().0.get("conv_nonexistent");
    assert!(found.map(|found| found.session().clone()).is_none());
}

#[test]
fn test_list_conversations_by_metadata() {
    let all = Conversations::new();
    let make = |value: Value| all.create(facts(&value), None);
    make(json!({ "agent_id": "agent1" }));
    make(json!({ "agent_id": "agent2" }));
    let third = make(json!({ "agent_id": "agent1", "session_id": "sess_1" }));
    let found = all.list(&[("agent_id", "agent1")]);
    assert_eq!(found.len(), 2);
    assert!(
        found
            .iter()
            .all(|one| one["metadata"]["agent_id"] == "agent1")
    );
    let found = all.list(&[("agent_id", "agent1"), ("session_id", "sess_1")]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["id"], third.id());
}

#[tokio::test]
async fn test_add_items() {
    let items = json!([{ "role": "user", "content": [{ "type": "text", "text": "Hello" }] }]);
    let [added, _] = add(&one(), items).await;
    assert_eq!(added.len(), 1);
    assert_eq!(added[0]["type"], "message");
    assert_eq!(added[0]["role"], "user");
    assert_eq!(added[0]["status"], "completed");
    assert_eq!(
        added[0]["content"],
        json!([{ "type": "text", "text": "Hello" }])
    );
}

#[tokio::test]
async fn test_add_and_list_items_preserves_marked_refusal_text() {
    let content = json!([{ "type": "refusal", "refusal": "I cannot help." }]);
    let items = json!([{ "role": "assistant", "content": content }]);
    for found in add(&one(), items).await {
        assert_eq!(found[0]["content"], content);
    }
}

#[tokio::test]
async fn test_add_and_list_items_preserves_mixed_text_and_refusal_order() {
    let items = json!([{ "role": "assistant", "content": [
        { "type": "output_text", "text": "Partial answer.", "annotations": [] },
        { "type": "refusal", "refusal": "I cannot continue." },
    ] }]);
    let content = json!([
        { "type": "text", "text": "Partial answer." },
        { "type": "refusal", "refusal": "I cannot continue." },
    ]);
    for found in add(&one(), items).await {
        assert_eq!(found[0]["content"], content);
    }
}

#[tokio::test]
async fn test_add_items_accepts_assistant_output_text() {
    let part = json!({ "type": "output_text", "text": "Prior answer", "annotations": [] });
    let items = json!([{ "role": "assistant", "content": [part] }]);
    for found in add(&one(), items).await {
        assert_eq!(found[0]["role"], "assistant");
        assert_eq!(found[0]["content"][0]["text"], "Prior answer");
    }
}

#[tokio::test]
async fn test_add_and_list_items_preserves_all_supported_message_parts() {
    let address = "https://example.com/photo.jpg?download=1";
    let items = json!([
        { "role": "system", "content": [
            { "type": "input_text", "text": "First instruction" },
            { "type": "text", "text": "Second instruction" },
        ] },
        { "role": "user", "content": [
            { "type": "input_image", "image_url": address, "detail": "high" },
            { "type": "input_image", "file_id": "file_image", "detail": "low" },
            { "type": "input_file", "file_data": "JVBERi0=", "filename": "report.pdf" },
            { "type": "input_file", "file_id": "file_audio", "filename": "recording.mp3" },
            { "type": "input_file", "file_id": "file_scan", "filename": "scan.jpg" },
        ] },
    ]);
    let place = one();
    for found in add(&place, items).await {
        assert_eq!(found.len(), 2);
        assert_eq!(found[0]["role"], "system");
        assert_eq!(found[0]["content"].as_array().unwrap().len(), 2);
        assert_eq!(found[1]["role"], "user");
        let parts = found[1]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0]["image_url"], address);
        assert_eq!(parts[0]["detail"], "high");
        assert_eq!(parts[1]["file_id"], "file_image");
        assert_eq!(parts[1]["detail"], "low");
        assert_eq!(parts[2]["file_url"], "data:application/pdf;base64,JVBERi0=");
        assert_eq!(parts[2]["filename"], "report.pdf");
        assert_eq!(parts[3]["file_id"], "file_audio");
        assert_eq!(parts[3]["filename"], "recording.mp3");
        assert_eq!(parts[4]["file_id"], "file_scan");
        let kinds = parts.iter().map(|part| part["type"].as_str().unwrap());
        let (image, file) = ("input_image", "input_file");
        assert_eq!(kinds.collect::<Vec<_>>(), [image, image, file, file, file]);
    }
    let messages = place.1.messages().await.unwrap();
    let kinds = messages[1].contents.iter().map(Content::media_type);
    let kinds: Vec<_> = kinds.collect();
    let expected = [
        Some("image/jpeg"),
        None,
        Some("application/pdf"),
        Some("audio/mpeg"),
        Some("image/jpeg"),
    ];
    assert_eq!(kinds, expected);
    let own = |place: usize, key: &str| {
        let content: &Content = &messages[1].contents[place];
        get_property(&content.additional_properties, "openai", key).cloned()
    };
    assert_eq!(own(0, "image_detail"), Some("high".into()));
    assert_eq!(own(1, "image_detail"), Some("low".into()));
    for place in 0..5 {
        let kind = if place < 2 {
            "input_image"
        } else {
            "input_file"
        };
        assert_eq!(own(place, "content_type"), Some(kind.into()));
    }
}

#[tokio::test]
async fn test_list_items() {
    let items = json!([
        { "role": "user", "content": [{ "type": "text", "text": "Hello" }] },
        { "role": "assistant", "content": [{ "type": "text", "text": "Hi there" }] },
    ]);
    let [_, listed] = add(&one(), items).await;
    assert_eq!(listed.len(), 2);
}

#[tokio::test]
async fn test_list_items_pagination() {
    let place = one();
    let item = |number| json!({ "role": "user", "content": format!("Message {number}") });
    let items: Vec<Value> = (0..5).map(item).collect();
    add(&place, items.into()).await;
    let page = place.1.items(3, None, Order::Ascending).await.unwrap();
    assert_eq!(page.items.len(), 3);
    assert!(page.has_more);
}

fn ids(items: &[Value]) -> Vec<String> {
    let ids = items
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned());
    ids.collect()
}

#[tokio::test]
async fn test_list_items_pagination_with_checkpoint_items() {
    let place = one();
    let items = json!([
        { "role": "user", "content": "first" },
        { "role": "assistant", "content": "second" },
    ]);
    add(&place, items).await;
    let conversation = &place.1;
    for _ in 0..2 {
        let checkpoint = WorkflowCheckpoint::new("workflow", "hash");
        conversation.checkpoints().save(&checkpoint).await.unwrap();
    }
    for order in [Order::Ascending, Order::Descending] {
        let all = conversation.items(100, None, order).await.unwrap();
        assert_eq!(all.items.len(), 4);
        let mut paged: Vec<String> = Vec::new();
        let mut has_more = true;
        while has_more {
            let after = paged.last().map(String::as_str);
            let page = conversation.items(1, after, order).await.unwrap();
            has_more = page.has_more;
            paged.extend(ids(&page.items));
        }
        assert_eq!(paged, ids(&all.items));
    }
}

#[tokio::test]
async fn test_list_items_converts_function_calls() {
    let (_, conversation) = one();
    let (question, answer) = ("What's the weather in SF?", "The weather is sunny, 65°F");
    let arguments = r#"{"city": "San Francisco"}"#;
    let result = r#"{"temperature": 65, "condition": "sunny"}"#;
    let call = Content::function_call("call_test123", "get_weather", arguments);
    let messages = [
        Message::user(question),
        Message::new(Role::ASSISTANT, vec![call]),
        tool_message(Content::function_result("call_test123", result)),
        Message::assistant(answer),
    ];
    conversation.add_messages(&messages).await.unwrap();
    let page = conversation
        .items(100, None, Order::Ascending)
        .await
        .unwrap();
    let items = page.items;
    assert_eq!(items.len(), 4);
    let text = |text: &str| json!([{ "type": "text", "text": text }]);
    assert_eq!(items[0]["type"], "message");
    assert_eq!(items[0]["role"], "user");
    assert_eq!(items[0]["content"], text(question));
    assert_eq!(items[1]["type"], "function_call");
    assert_eq!(items[1]["call_id"], "call_test123");
    assert_eq!(items[1]["name"], "get_weather");
    assert_eq!(items[1]["arguments"], arguments);
    assert_eq!(items[1]["status"], "completed");
    assert_eq!(items[2]["type"], "function_call_output");
    assert_eq!(items[2]["call_id"], "call_test123");
    assert_eq!(items[2]["output"], result);
    assert_eq!(items[2]["status"], "completed");
    assert_eq!(items[3]["role"], "assistant");
    assert_eq!(items[3]["content"], text(answer));
}

#[tokio::test]
async fn test_list_items_handles_images_and_files() {
    let (_, conversation) = one();
    let image = "data:image/png;base64,iVBORw0KGgo=";
    let file = "data:application/pdf;base64,JVBERi0=";
    let message = Message::new(
        Role::USER,
        vec![
            Content::text("Check this image and PDF"),
            Content::uri(image, Some("image/png")).unwrap(),
            Content::uri(file, Some("application/pdf")).unwrap(),
        ],
    );
    conversation.add_messages(&[message]).await.unwrap();
    let page = conversation
        .items(100, None, Order::Ascending)
        .await
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0]["role"], "user");
    let content = &page.items[0]["content"];
    assert_eq!(content.as_array().unwrap().len(), 3);
    assert_eq!(content[0]["text"], "Check this image and PDF");
    assert_eq!(content[1]["type"], "input_image");
    assert_eq!(content[1]["image_url"], image);
    assert_eq!(content[1]["detail"], "auto");
    assert_eq!(content[2]["type"], "input_file");
    assert_eq!(content[2]["file_url"], file);
}
