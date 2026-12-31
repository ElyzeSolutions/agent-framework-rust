//! Outputs that are no answers of agents.

use agent_framework_core::types::{AgentResponse, Content, Message, Role};
use agent_framework_workflows::{DataValue, WorkflowData as _};
use serde_json::json;

use super::super::{agent, live, texts, update_texts, whole, yielding};

#[tokio::test]
async fn test_workflow_as_agent_yield_output_with_chat_message() {
    let message = Message::assistant("response text").with_author("custom-author");
    let answer = whole(&agent(&yielding(vec![message])), "test").await;
    let [message] = &*answer.messages else {
        panic!("one message: {answer:?}");
    };
    assert_eq!(message.role, Role::ASSISTANT);
    assert_eq!(message.text(), "response text");
    assert_eq!(message.author_name.as_deref(), Some("custom-author"));
}

#[tokio::test]
async fn test_workflow_as_agent_yield_output_sets_raw_representation() {
    let outputs = vec![
        "simple string".to_owned().into_value(),
        Content::text("text content").into_value(),
        DataValue::json(json!({"value": 42})),
    ];
    let (updates, _) = live(&agent(&yielding(outputs.clone())), "test").await;
    let raw: Vec<DataValue> = updates
        .iter()
        .filter_map(|update| update.raw.get().cloned())
        .collect();
    assert_eq!(raw, outputs);
    let expected = ["simple string", "text content", r#"{"value":42}"#];
    assert_eq!(update_texts(&updates), expected);
}

#[tokio::test]
async fn test_workflow_as_agent_yield_output_with_list_of_chat_messages() {
    let parts = vec![Content::text("third"), Content::text("fourth")];
    let list = vec![
        Message::assistant("first message"),
        Message::assistant("second message"),
        Message::new(Role::ASSISTANT, parts),
    ];
    let agent = agent(&yielding(vec![list]));
    let (updates, _) = live(&agent, "test").await;
    assert_eq!(updates.len(), 3);
    let joined = AgentResponse::from_updates(updates).unwrap();
    let expected = ["first message", "second message", "thirdfourth"];
    assert_eq!(texts(&joined.messages), expected);
    let answer = whole(&agent, "test").await;
    let expected = ["first message", "second message", "third fourth"];
    assert_eq!(texts(&answer.messages), expected);
}
