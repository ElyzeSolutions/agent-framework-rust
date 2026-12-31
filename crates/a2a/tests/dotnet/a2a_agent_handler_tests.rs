//! The agent behind a server.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::{RequestHandler as _, ServiceParams};
use agent_framework_a2a::{A2AExecutor, A2AExecutorBuilder, A2AServer, Answers};
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, ContinuationToken};
use serde_json::json;

use crate::fake_agent::{FakeAgent, all, part};
use crate::remote::in_time;

mod artifacts;
mod messages;
mod requests;
mod sessions;
mod tasks;

/// A message to the agent.
pub fn hello() -> SendMessageRequest {
    SendMessageRequest {
        message: Message::new(Role::User, vec![Part::text("Hello")]),
        configuration: None,
        metadata: None,
        tenant: None,
    }
}

/// The same message in a conversation.
fn hello_in(context_id: &str) -> SendMessageRequest {
    let mut request = hello();
    request.message.context_id = Some(context_id.to_owned());
    request
}

fn returning_immediately(value: bool) -> SendMessageRequest {
    SendMessageRequest {
        configuration: Some(SendMessageConfiguration {
            accepted_output_modes: None,
            task_push_notification_config: None,
            history_length: None,
            return_immediately: Some(value),
        }),
        ..hello()
    }
}

fn builder(agent: &FakeAgent) -> A2AExecutorBuilder {
    A2AExecutor::builder(agent.clone())
}

fn server(executor: A2AExecutorBuilder, answers: Answers) -> A2AServer {
    let server = A2AServer::builder(executor.build().unwrap());
    server.answers(answers).build()
}

/// The answer to a whole message or to a stream, item by item.
pub async fn try_send(
    server: &A2AServer,
    request: SendMessageRequest,
    is_streamed: bool,
) -> Result<Vec<StreamResponse>, A2AError> {
    let params = ServiceParams::new();
    if is_streamed {
        let events = in_time(server.send_streaming_message(&params, request)).await?;
        return all(events).await.into_iter().collect();
    }
    let answer = in_time(server.send_message(&params, request)).await?;
    Ok(vec![match answer {
        SendMessageResponse::Task(task) => StreamResponse::Task(task),
        SendMessageResponse::Message(message) => StreamResponse::Message(message),
    }])
}

/// The one message of an answer.
pub fn message(items: &[StreamResponse]) -> &Message {
    match items {
        [StreamResponse::Message(message)] => message,
        other => panic!("not one message: {other:?}"),
    }
}

/// The message that a server without tasks answers.
async fn message_of(
    executor: A2AExecutorBuilder,
    request: SendMessageRequest,
    is_streamed: bool,
) -> Message {
    let server = server(executor, Answers::Messages);
    let items = try_send(&server, request, is_streamed).await.unwrap();
    message(&items).clone()
}

/// The task that a server gives when the agent is ready.
async fn task_of(executor: A2AExecutorBuilder, request: SendMessageRequest) -> Task {
    let server = server(executor, Answers::Tasks);
    match try_send(&server, request, false).await.unwrap().remove(0) {
        StreamResponse::Task(task) => task,
        other => panic!("no task: {other:?}"),
    }
}

/// The texts of the artifacts of a task.
fn artifacts_of(task: &Task) -> Vec<Vec<&str>> {
    task.artifacts
        .iter()
        .flatten()
        .map(|artifact| {
            artifact
                .parts
                .iter()
                .map(|part| part.as_text().unwrap())
                .collect()
        })
        .collect()
}

fn chunks() -> Vec<AgentResponseUpdate> {
    vec![part(Some("m1"), "chunk 1"), part(Some("m1"), "chunk 2")]
}

/// An answer whose work goes on somewhere else.
fn with_token(mut answer: AgentResponse) -> AgentResponse {
    let token: ContinuationToken = serde_json::from_value(json!({"id": "job-1"})).unwrap();
    answer.continuation_token = Some(token);
    answer
}
