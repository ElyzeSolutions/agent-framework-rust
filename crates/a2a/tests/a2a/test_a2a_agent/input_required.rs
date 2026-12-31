//! The other agent asks something.

use agent_framework_a2a::input_request_id;
use agent_framework_a2a::protocol::*;
use agent_framework_core::types::{AgentResponse, Content};
use agent_framework_core::{AgentExt as _, RunRequest};
use serde_json::json;

use crate::remote::*;

const ASKS: TaskState = TaskState::InputRequired;
const GENERIC: &str = "Remote A2A task requires input.";

/// The only question of an answer.
fn question(answer: &AgentResponse) -> &Content {
    let requests: Vec<_> = answer.user_input_requests().collect();
    assert_eq!(requests.len(), 1);
    requests[0]
}

fn deployment() -> Message {
    let parts = ["Choose a deployment.", "Options: blue or green."].map(Part::text);
    says_parts("input-request", parts.into())
}

fn document() -> Message {
    let file = Part::url("hosted://files/report.pdf");
    says_parts(
        "input-request",
        vec![Part::text("Review the attached document."), file],
    )
}

fn check_document(answer: &AgentResponse) {
    let request = question(answer);
    let text = "Review the attached document.\nhosted://files/report.pdf";
    assert_eq!(request.as_text(), Some(text));
    let message = &request.additional_properties["a2a_input_required_message"];
    assert_eq!(message["parts"][1]["url"], "hosted://files/report.pdf");
}

fn asking(task_id: &str, message: Message) -> Task {
    let mut task = task(task_id, "ctx-input", ASKS);
    task.status.message = Some(message);
    task
}

#[tokio::test]
async fn test_input_required_task_emits_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-input", "test-context", ASKS));
    let answer = whole(&agent, background("Need input")).await;
    assert_eq!(question(&answer).as_text(), Some(GENERIC));
    let token = token_json(answer.continuation_token.as_ref());
    assert_eq!(token["task_id"], "task-input");
}

#[tokio::test]
async fn test_background_input_required_preserves_request_and_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(doing(
        "task-input-prompt",
        "ctx-input",
        ASKS,
        "Approve deployment?",
    ));
    let answer = whole(&agent, background("Need input")).await;
    assert_eq!(question(&answer).as_text(), Some("Approve deployment?"));
    let token = json!({"task_id": "task-input-prompt", "context_id": "ctx-input"});
    assert_eq!(token_json(answer.continuation_token.as_ref()), token);
}

#[tokio::test]
async fn test_poll_task_input_required_preserves_request_and_continuation_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let request = says("poll-input-request", "Approve deployment?");
    remote.set_task(Ok(asking("task-poll-input", request)));
    let answer = agent.poll_task(&token("task-poll-input")).await.unwrap();
    assert_eq!(question(&answer).as_text(), Some("Approve deployment?"));
    let token = json!({"task_id": "task-poll-input", "context_id": "ctx-input"});
    assert_eq!(token_json(answer.continuation_token.as_ref()), token);
}

#[tokio::test]
async fn test_streaming_input_required_emits_content() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let text = "What is your name?";
    remote.add(changed(
        "task-status",
        ASKS,
        Some(says("msg-input-req", text)),
    ));
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(updates.len(), 1);
    assert_eq!(updates[0].text(), text);
    assert_eq!(updates[0].message_id.as_deref(), Some("msg-input-req"));
    let of_update: Vec<_> = updates[0].user_input_requests().collect();
    assert_eq!(of_update.len(), 1);
    assert_eq!(of_update[0].as_text(), Some(text));
    let id = input_request_id(of_update[0]);
    assert_eq!(id, input_request_id(question(&answer)));
    assert!(id.is_some_and(|id| id != "task-status"));
}

#[tokio::test]
async fn test_streaming_background_input_required_preserves_request_and_token() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    let request = Some(says("msg-input-req", "Approve deployment?"));
    remote.add(changed("task-status-background", ASKS, request));
    let (updates, answer) = streamed(&agent, background("Hello")).await;
    assert_eq!(updates.len(), 1);
    assert_eq!(question(&answer).as_text(), Some("Approve deployment?"));
    let token = json!({"task_id": "task-status-background", "context_id": "ctx"});
    assert_eq!(token_json(updates[0].continuation_token.as_ref()), token);
}

#[tokio::test]
async fn test_streaming_input_required_without_message_emits_generic_request() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(changed("task-status-no-message", ASKS, None));
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(updates.len(), 1);
    let request = question(&answer);
    assert_eq!(request.as_text(), Some(GENERIC));
    assert!(input_request_id(request).is_some_and(|id| id != "task-status-no-message"));
}

#[tokio::test]
async fn test_streaming_input_required_multipart_prompt_remains_one_complete_request() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(changed("task-status-multipart", ASKS, Some(deployment())));
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(updates.len(), 1);
    let text = "Choose a deployment.\nOptions: blue or green.";
    assert_eq!(question(&answer).as_text(), Some(text));
}

#[tokio::test]
async fn test_streaming_input_required_prompt_preserves_non_text_parts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(changed("task-status-file", ASKS, Some(document())));
    let (updates, answer) = streamed(&agent, RunRequest::new("Hello")).await;
    assert_eq!(updates.len(), 1);
    check_document(&answer);
}

#[tokio::test]
async fn test_input_required_exposes_stable_user_input_request() {
    for is_streamed in [false, true] {
        let remote = Remote::default();
        let agent = remote.agent().await;
        remote.add(doing("task-input", "ctx-input", ASKS, "What is your name?"));
        let answer = if is_streamed {
            let (updates, answer) = streamed(&agent, RunRequest::new("Start")).await;
            assert_eq!(updates.len(), 1);
            let of_update = updates[0].user_input_requests().next().unwrap();
            assert_eq!(
                input_request_id(of_update),
                input_request_id(question(&answer))
            );
            answer
        } else {
            agent.run("Start").await.unwrap()
        };
        let request = question(&answer);
        assert_eq!(request.as_text(), Some("What is your name?"));
        assert!(input_request_id(request).is_some_and(|id| id != "task-input"));
    }
}

#[tokio::test]
async fn test_input_required_without_message_exposes_generic_user_input_request() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(task("task-input-no-message", "ctx-input", ASKS));
    let answer = agent.run("Start").await.unwrap();
    let request = question(&answer);
    assert_eq!(request.as_text(), Some(GENERIC));
    assert!(input_request_id(request).is_some_and(|id| id != "task-input-no-message"));
}

#[tokio::test]
async fn test_input_required_multipart_prompt_remains_one_complete_request() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(asking("task-input-multipart", deployment()));
    let answer = agent.run("Start").await.unwrap();
    let text = "Choose a deployment.\nOptions: blue or green.";
    assert_eq!(question(&answer).as_text(), Some(text));
}

#[tokio::test]
async fn test_input_required_prompt_preserves_non_text_parts() {
    let remote = Remote::default();
    let agent = remote.agent().await;
    remote.add(asking("task-input-file", document()));
    check_document(&agent.run("Start").await.unwrap());
}
