//! The answer of a whole task.

use agent_framework_a2a::protocol::*;
use agent_framework_core::RunRequest;
use agent_framework_core::types::{AgentResponse, Role as OwnRole};
use serde_json::json;

use crate::remote::*;

/// The states in which a task ended without its goal.
pub const LOST: [TaskState; 3] = [TaskState::Failed, TaskState::Canceled, TaskState::Rejected];

/// A task with these artifacts and a message of its state.
pub fn telling(state: TaskState, artifacts: &[(&str, &str)], message: Option<Message>) -> Task {
    Task {
        status: status(state, message),
        ..done("task-1", artifacts)
    }
}

/// The answers of an agent whose task is this one: at once, and to a caller that follows it.
pub async fn answers(task: Task) -> [AgentResponse; 2] {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task.clone());
    let sent = whole(&agent, RunRequest::new("Start a task")).await;
    remote.set_task(Ok(task));
    let polled = in_time(agent.poll_task(&token("task-1"))).await.unwrap();
    [sent, polled]
}

pub fn texts(answer: &AgentResponse) -> Vec<String> {
    let messages = answer.messages.iter();
    messages
        .map(agent_framework_core::types::Message::text)
        .collect()
}

#[tokio::test]
async fn to_chat_messages_with_status_message_includes_status_contents() {
    for state in LOST.into_iter().chain([TaskState::AuthRequired]) {
        let message = says("status-message", "What is your destination?");
        for answer in answers(telling(state.clone(), &[], Some(message.clone()))).await {
            assert_eq!(texts(&answer), ["What is your destination?"], "{state:?}");
            assert_eq!(answer.messages[0].role, OwnRole::ASSISTANT);
        }
    }
}

#[tokio::test]
async fn to_chat_messages_with_artifacts_and_status_message_includes_both() {
    for state in LOST {
        let message = says("status-message", "Need more info");
        let artifacts = [("a", "partial result")];
        for answer in answers(telling(state.clone(), &artifacts, Some(message.clone()))).await {
            assert_eq!(
                texts(&answer),
                ["partial result", "Need more info"],
                "{state:?}"
            );
        }
    }
}

#[tokio::test]
async fn with_null_or_empty_status_message_preserves_artifacts() {
    for message in [None, Some(says_parts("empty-status", Vec::new()))] {
        let mut task = telling(TaskState::Failed, &[("a", "Partial result")], message);
        let artifact = &mut task.artifacts.as_mut().unwrap()[0];
        artifact.metadata = metadata(json!({"artifact-key": "artifact-value"}));
        artifact.parts[0].metadata = metadata(json!({"part-key": "part-value"}));
        for answer in answers(task).await {
            assert_eq!(texts(&answer), ["Partial result"]);
            let found = property(&answer.additional_properties, "/a2a/artifact-key");
            assert_eq!(found, "artifact-value");
            let content = &answer.messages[0].contents[0];
            assert_eq!(content.additional_properties["part-key"], "part-value");
        }
    }
}

#[tokio::test]
async fn to_ai_contents_with_multiple_artifacts_flatten_all_contents() {
    let mut task = done("task-1", &[("a", "content1"), ("b", "content2")]);
    let parts = &mut task.artifacts.as_mut().unwrap()[1].parts;
    parts.push(Part::text("content3"));
    for answer in answers(task).await {
        let contents = answer.messages.iter().flat_map(|message| &message.contents);
        // Texts of one message that stand side by side join, as in Python.
        let texts: Vec<_> = contents.map(|content| content.as_text().unwrap()).collect();
        assert_eq!(texts, ["content1", "content2content3"]);
    }
}
