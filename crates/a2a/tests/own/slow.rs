//! Readers that are slower than the agent.

use std::time::Duration;

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::{RequestHandler as _, ServiceParams};
use agent_framework_a2a::{A2AExecutor, A2AServer};
use agent_framework_core::types::{Content, Message as OwnMessage, Role as OwnRole};
use futures_util::StreamExt as _;

use crate::fake_agent::{FakeAgent, part};
use crate::remote::in_time;

const PARTS: usize = 2000;

fn server(agent: &FakeAgent) -> A2AServer {
    let executor = A2AExecutor::builder(agent.clone()).build().unwrap();
    A2AServer::builder(executor).build()
}

fn long() -> FakeAgent {
    let parts = (0..PARTS).map(|at| part(Some("m"), &format!("{at} ")));
    FakeAgent::streaming(parts.collect())
}

pub fn hello() -> SendMessageRequest {
    let message = Message::new(Role::User, vec![Part::text("Hello")]);
    SendMessageRequest {
        message,
        configuration: None,
        metadata: None,
        tenant: None,
    }
}

/// Waits for the end of the task, as somebody who comes back later.
pub async fn ended(server: &A2AServer, id: &str) -> Task {
    in_time(async {
        loop {
            let request = GetTaskRequest {
                id: id.to_owned(),
                history_length: None,
                tenant: None,
            };
            let task = server.get_task(&ServiceParams::new(), request).await;
            let task = task.unwrap();
            if task.status.state.is_terminal() {
                return task;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

fn results(events: &[StreamResponse]) -> usize {
    let is_result = |event: &&StreamResponse| matches!(event, StreamResponse::ArtifactUpdate(_));
    events.iter().filter(is_result).count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_reader_gets_the_whole_answer() {
    let server = server(&long());
    let headers = ServiceParams::new();
    let stream = server.send_streaming_message(&headers, hello()).await;
    let mut stream = stream.unwrap();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    let StreamResponse::Task(task) = first else {
        panic!("a stream begins with the task");
    };
    // The agent does not wait for the reader.
    let task = ended(&server, &task.id).await;
    assert_eq!(task.status.state, TaskState::Completed);
    let mut rest = Vec::new();
    while let Some(event) = in_time(stream.next()).await {
        rest.push(event.unwrap());
    }
    assert_eq!(results(&rest), PARTS);
    let Some(StreamResponse::StatusUpdate(end)) = rest.last() else {
        panic!("a stream ends with a state");
    };
    assert_eq!(end.status.state, TaskState::Completed);
}

/// The task goes on without the reader, and not slower.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reader_that_leaves_does_not_hold_the_agent() {
    let server = server(&long());
    let headers = ServiceParams::new();
    let stream = server.send_streaming_message(&headers, hello()).await;
    let mut stream = stream.unwrap();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    drop(stream);
    let StreamResponse::Task(task) = first else {
        panic!("a stream begins with the task");
    };
    let task = ended(&server, &task.id).await;
    assert_eq!(task.status.state, TaskState::Completed);
    assert_eq!(task.artifacts.unwrap()[0].parts.len(), PARTS);
}

/// Somebody who comes back to a task can be slow too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_slow_second_reader_gets_the_rest() {
    let agent = long();
    let server = server(&agent);
    let headers = ServiceParams::new();
    for _ in 0..2 {
        let stream = server.send_streaming_message(&headers, hello()).await;
        let mut stream = stream.unwrap();
        let first = in_time(stream.next()).await.unwrap().unwrap();
        let StreamResponse::Task(task) = first else {
            panic!("a stream begins with the task");
        };
        let request = SubscribeToTaskRequest {
            id: task.id.clone(),
            tenant: None,
        };
        let second = server.subscribe_to_task(&headers, request).await;
        ended(&server, &task.id).await;
        let mut second = second.unwrap();
        let Some(Ok(StreamResponse::Task(known))) = in_time(second.next()).await else {
            panic!("a second stream begins with the task too");
        };
        let known = known.artifacts.unwrap_or_default();
        let known = known.first().map_or(0, |artifact| artifact.parts.len());
        let mut rest = Vec::new();
        while let Some(event) = in_time(second.next()).await {
            rest.push(event.unwrap());
        }
        assert_eq!(known + results(&rest), PARTS);
    }
}

/// All messages of a whole answer come at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_whole_answer_can_have_many_messages() {
    let message = |at| OwnMessage::new(OwnRole::ASSISTANT, vec![Content::text(format!("{at}"))]);
    let messages: Vec<_> = (0..300).map(message).collect();
    let server = server(&FakeAgent::answering(messages));
    for _ in 0..30 {
        let answer = in_time(server.send_message(&ServiceParams::new(), hello())).await;
        let SendMessageResponse::Task(task) = answer.unwrap() else {
            panic!("the server answers with tasks");
        };
        assert_eq!(task.artifacts.unwrap().len(), 300);
    }
}
