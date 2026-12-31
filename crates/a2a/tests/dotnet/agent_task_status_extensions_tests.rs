//! A new state of a task in a stream.

use agent_framework_a2a::protocol::*;
use agent_framework_core::RunRequest;
use agent_framework_core::types::{AgentResponseUpdate, ContentKind, Role as OwnRole};
use serde_json::json;

use crate::a2a_agent_task_extensions_tests::LOST;
use crate::remote::*;

/// The updates that a reader gets for one new state.
async fn updates(event: TaskStatusUpdateEvent) -> Vec<AgentResponseUpdate> {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(event);
    streamed(&agent, RunRequest::new("Hello")).await.0
}

fn shown() -> impl Iterator<Item = TaskState> {
    LOST.into_iter().chain([TaskState::AuthRequired])
}

#[tokio::test]
async fn to_chat_message_with_null_message_returns_null() {
    for state in shown() {
        assert_eq!(updates(changed("task-1", state, None)).await.len(), 0);
    }
}

#[tokio::test]
async fn to_chat_message_with_empty_message_parts_returns_null() {
    for state in shown() {
        let message = Some(says_parts("m", Vec::new()));
        assert_eq!(updates(changed("task-1", state, message)).await.len(), 0);
    }
}

#[tokio::test]
async fn to_chat_message_with_status_message_returns_status_contents() {
    for state in shown() {
        let texts = ["First request", "Second request", "Third request"];
        let message = says_parts("m", texts.map(Part::text).into());
        let updates = updates(changed("task-1", state, Some(message))).await;
        assert_eq!(updates.len(), 1);
        let contents = updates[0].contents.iter();
        let found: Vec<_> = contents.map(|content| content.as_text().unwrap()).collect();
        assert_eq!(found, texts);
    }
}

#[tokio::test]
async fn to_chat_message_with_text_parts_sets_raw_representation_and_additional_properties_correctly()
 {
    for state in shown() {
        let mut part = Part::text("Input request");
        part.metadata = metadata(json!({"key1": "value1", "key2": "value2"}));
        let message = says_parts("m", vec![part.clone()]);
        let updates = updates(changed("task-1", state, Some(message))).await;
        let content = &updates[0].contents[0];
        assert_eq!(content.additional_properties["key1"], "value1");
        assert_eq!(content.additional_properties["key2"], "value2");
        assert_eq!(content.raw.get::<Part>(), Some(&part));
    }
}

#[tokio::test]
async fn to_chat_message_with_non_text_parts_preserves_content_and_metadata() {
    for state in shown() {
        let mut parts = vec![
            Part::url("https://example.com/details.pdf"),
            Part::raw(vec![1, 2, 3]),
            Part::data(json!({"action": "retry", "retryable": true})),
        ];
        parts[0].media_type = Some("application/pdf".to_owned());
        parts[1].filename = Some("details.bin".to_owned());
        for part in &mut parts {
            part.metadata = metadata(json!({"part-key": "part-value"}));
        }
        let mut message = says_parts("status-message", parts);
        message.metadata = metadata(json!({"reason": {"code": "needs-attention"}}));
        let updates = updates(changed("task-1", state, Some(message))).await;
        let update = &updates[0];
        assert_eq!(update.role, Some(OwnRole::ASSISTANT));
        assert_eq!(update.message_id.as_deref(), Some("status-message"));
        let properties = update.additional_properties.as_ref().unwrap();
        assert_eq!(property(properties, "/a2a/reason/code"), "needs-attention");
        let [file, bytes, data] = &update.contents[..] else {
            panic!("{:?}", update.contents);
        };
        let ContentKind::Uri(file_body) = &file.kind else {
            panic!("{file:?}");
        };
        assert_eq!(file_body.uri, "https://example.com/details.pdf");
        assert_eq!(file_body.media_type.as_deref(), Some("application/pdf"));
        let ContentKind::Data(bytes_body) = &bytes.kind else {
            panic!("{bytes:?}");
        };
        assert_eq!(bytes_body.name.as_deref(), Some("details.bin"));
        assert_eq!(bytes_body.uri, "data:application/octet-stream;base64,AQID");
        let read: serde_json::Value = serde_json::from_str(data.as_text().unwrap()).unwrap();
        assert_eq!(read, json!({"action": "retry", "retryable": true}));
        for content in &update.contents {
            assert_eq!(content.additional_properties["part-key"], "part-value");
        }
    }
}
