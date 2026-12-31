//! Metadata of the protocol in the properties of answers.

use agent_framework_a2a::protocol::*;
use agent_framework_core::types::{AgentResponse, JsonMap};
use agent_framework_core::{AgentExt as _, RunRequest};
use serde_json::{Value, json};

use crate::remote::*;

/// The metadata of the answer to one item.
async fn metadata_after(item: impl Into<Item>) -> Value {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(item);
    let AgentResponse {
        additional_properties: properties,
        ..
    } = agent.run("go").await.unwrap();
    // The old name holds the same.
    assert_eq!(
        property(&properties, "/a2a"),
        property(&properties, "/a2a_metadata")
    );
    property(&properties, "/a2a")
}

#[tokio::test]
async fn test_message_metadata_propagated() {
    let sent = json!({"source": "server", "trace_id": "abc"});
    let mut message = says("msg-meta", "hi");
    message.metadata = metadata(sent.clone());
    assert_eq!(metadata_after(message).await, sent);
}

#[tokio::test]
async fn test_artifact_metadata_propagated() {
    let sent = json!({"artifact_key": "artifact_value"});
    let mut task = done("task-art-meta", &[("a1", "result")]);
    task.artifacts.as_mut().unwrap()[0].metadata = metadata(sent.clone());
    assert_eq!(metadata_after(task).await, sent);
}

#[tokio::test]
async fn test_task_metadata_propagated_to_response() {
    let sent = json!({"task_key": "task_value"});
    let mut task = done("task-meta", &[("a1", "done")]);
    task.metadata = metadata(sent.clone());
    assert_eq!(metadata_after(task).await, sent);
}

/// The properties of the first update of a stream.
async fn first_properties(remote: &Remote) -> JsonMap {
    let agent = remote.agent().await;
    let (updates, _) = streamed(&agent, RunRequest::new("hello")).await;
    updates[0].additional_properties.clone().unwrap()
}

#[tokio::test]
async fn test_task_artifact_update_event_metadata_merged() {
    let remote = Remote::default();
    let mut event = chunk("task-ae", "a1", Part::text("chunk"), false);
    event.artifact.metadata = metadata(json!({"from_artifact": true}));
    event.metadata = metadata(json!({"from_event": true}));
    remote.add(event);
    remote.add(done("task-ae", &[("a1", "chunk")]));
    let properties = first_properties(&remote).await;
    let merged = json!({"from_artifact": true, "from_event": true});
    assert_eq!(properties["a2a"], merged);
    assert_eq!(properties["a2a_metadata"], merged);
}

#[tokio::test]
async fn test_task_status_update_event_metadata_merged() {
    let remote = Remote::default();
    let mut message = says("m1", "need input");
    message.metadata = metadata(json!({"msg_key": "msg_val"}));
    let mut event = changed("task-se", TaskState::InputRequired, Some(message));
    event.metadata = metadata(json!({"event_key": "event_val"}));
    remote.add(event);
    let properties = first_properties(&remote).await;
    let merged = json!({"msg_key": "msg_val", "event_key": "event_val"});
    assert_eq!(properties["a2a_metadata"], merged);
}

#[tokio::test]
async fn test_history_message_metadata_propagated() {
    let sent = json!({"history_key": "history_value"});
    let mut message = says("h1", "reply");
    message.metadata = metadata(sent.clone());
    let mut task = task("task-hist", "ctx", TaskState::Completed);
    task.history = Some(vec![message]);
    assert_eq!(metadata_after(task).await, sent);
}

#[tokio::test]
async fn test_continuation_token_update_carries_task_metadata() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let mut task = task("task-cont", "ctx", TaskState::Working);
    task.metadata = metadata(json!({"bg_key": "bg_value"}));
    remote.add(task);
    let answer = whole(&agent, background("go")).await;
    assert!(answer.continuation_token.is_some());
    let found = property(&answer.additional_properties, "/a2a_metadata/bg_key");
    assert_eq!(found, "bg_value");
}

#[tokio::test]
async fn test_none_metadata_leaves_additional_properties_empty() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(says("msg-none", "no meta"));
    let answer = agent.run("hello").await.unwrap();
    assert_eq!(answer.additional_properties.len(), 0);
}
