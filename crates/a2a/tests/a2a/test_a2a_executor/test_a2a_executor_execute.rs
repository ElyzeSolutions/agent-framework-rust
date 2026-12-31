//! Running the agent for a task.

use agent_framework_a2a::server::AgentExecutor as _;
use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{ChatOptions, Delivery};

use super::*;
use crate::fake_agent::{assistant, part};

const GOOD: [TaskState; 3] = [
    TaskState::Submitted,
    TaskState::Working,
    TaskState::Completed,
];

#[tokio::test]
async fn test_execute_with_existing_task_succeeds() {
    let agent = FakeAgent::saying("Hello back");
    let events = events(&executor(&agent), context("Hello")).await;
    assert_eq!(states(&events), GOOD);
    let requests = agent.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].session.as_ref().unwrap().id(), "ctx-123");
}

#[tokio::test]
async fn test_execute_creates_task_when_not_exists() {
    let executor = executor(&FakeAgent::saying("Response"));
    let context = ExecutorContext {
        stored_task: None,
        ..context("Hello")
    };
    let message = context.message.clone().unwrap();
    let events = events(&executor, context).await;
    let StreamResponse::Task(task) = &events[0] else {
        panic!("the first event is no task");
    };
    assert_eq!((&*task.id, &*task.context_id), ("task-123", "ctx-123"));
    assert_eq!(task.history, Some(vec![message]));
    let is_task = |event: &&StreamResponse| matches!(event, StreamResponse::Task(_));
    assert_eq!(events.iter().filter(is_task).count(), 1);
}

async fn refusal(context: ExecutorContext) -> String {
    let agent = FakeAgent::saying("Hi");
    let events = all(executor(&agent).execute(context)).await;
    assert_eq!(events.len(), 1);
    assert_eq!(agent.requests().len(), 0);
    events[0].as_ref().unwrap_err().message.clone()
}

#[tokio::test]
async fn test_execute_raises_error_when_context_id_missing() {
    let context = ExecutorContext {
        context_id: String::new(),
        ..context("Hello")
    };
    assert!(refusal(context).await.contains("Context ID"));
}

#[tokio::test]
async fn test_execute_raises_error_when_message_missing() {
    let context = ExecutorContext {
        message: None,
        ..context("Hello")
    };
    assert!(refusal(context).await.contains("Message"));
}

#[tokio::test]
async fn test_execute_handles_cancelled_error() {
    let agent = FakeAgent::failing(Error::new(ErrorKind::Cancelled, "stopped"));
    let events = events(&executor(&agent), context("Hello")).await;
    assert_eq!(states(&events).last(), Some(&TaskState::Canceled));
}

/// Python always tells the text of the error. Here the program must allow it, because the text can have secrets.
#[tokio::test]
async fn test_execute_handles_generic_exception() {
    let agent = || FakeAgent::failing(Error::new(ErrorKind::Agent, "Test error"));
    let telling = A2AExecutor::builder(agent()).tell_errors().build().unwrap();
    let general = "The agent encountered an unexpected error and could not complete the request.";
    for (executor, expected) in [(telling, "Test error"), (executor(&agent()), general)] {
        let events = events(&executor, context("Hello")).await;
        let Some(StreamResponse::StatusUpdate(end)) = events.last() else {
            panic!("the last event is no status");
        };
        assert_eq!(end.status.state, TaskState::Failed);
        let message = end.status.message.as_ref().unwrap();
        assert_eq!(message.role, Role::Agent);
        assert_eq!(message.parts, [Part::text(expected)]);
    }
}

#[tokio::test]
async fn test_execute_processes_multiple_response_messages() {
    let messages = ["First", "Second"].map(|text| assistant(vec![Content::text(text)]));
    let agent = FakeAgent::answering(messages.into());
    let events = events(&executor(&agent), context("Hello")).await;
    let results = results(&events);
    let texts: Vec<_> = results
        .iter()
        .map(|one| text(&one.artifact.parts[0]))
        .collect();
    assert_eq!(texts, ["First", "Second"]);
    assert_ne!(
        results[0].artifact.artifact_id,
        results[1].artifact.artifact_id
    );
}

#[tokio::test]
async fn test_execute_passes_query_to_run() {
    let agent = FakeAgent::saying("Response");
    events(&executor(&agent), context("Hello agent")).await;
    let request = &agent.requests()[0];
    assert_eq!(request.input.len(), 1);
    assert_eq!(request.input[0].text(), "Hello agent");
    assert_eq!(request.delivery, Delivery::Whole);
}

#[tokio::test]
async fn test_execute_with_stream_enabled() {
    let agent = FakeAgent::streaming(vec![part(Some("m"), "Hello "), part(Some("m"), "you")]);
    let builder = A2AExecutor::builder(agent.clone()).stream(true);
    let events = events(&builder.build().unwrap(), context("Hello agent")).await;
    let request = &agent.requests()[0];
    assert_eq!(request.input[0].text(), "Hello agent");
    assert_eq!(request.delivery, Delivery::Streamed);
    assert_eq!(results(&events).len(), 2);
    assert_eq!(states(&events), GOOD);
}

#[tokio::test]
async fn test_execute_with_run_kwargs() {
    let agent = FakeAgent::saying("Response");
    let options = ChatOptions {
        temperature: Some(0.5),
        max_tokens: Some(100),
        ..ChatOptions::default()
    };
    let builder = A2AExecutor::builder(agent.clone()).options(options);
    events(&builder.build().unwrap(), context("Hello agent")).await;
    let request = &agent.requests()[0];
    assert_eq!(request.options.temperature, Some(0.5));
    assert_eq!(request.options.max_tokens, Some(100));
}
