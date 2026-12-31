//! `packages/a2a/tests/test_a2a_executor.py`.
//!
//! Python puts a whole message of the agent into a working status. The server of the Rust SDK keeps no message of an old status, and a
//! framework client does not show a working status in a stream. So the answer would be lost, and here a whole message is an artifact,
//! as in the .NET version.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::ExecutorContext;
use agent_framework_a2a::{A2AExecutor, TaskPlace};
use serde_json::{Value, json};

use crate::fake_agent::{FakeAgent, all};

mod test_a2a_executor_cancel;
mod test_a2a_executor_execute;
mod test_a2a_executor_forwarded_kwargs;
mod test_a2a_executor_handle_events;
mod test_a2a_executor_initialization;
mod test_a2a_executor_integration;

/// The request of a server with a task that it knows.
fn context(text: &str) -> ExecutorContext {
    let task = crate::remote::task("task-123", "ctx-123", TaskState::Submitted);
    ExecutorContext {
        message: Some(Message::new(Role::User, vec![Part::text(text)])),
        task_id: "task-123".to_owned(),
        stored_task: Some(task),
        context_id: "ctx-123".to_owned(),
        metadata: None,
        user: None,
        service_params: std::collections::HashMap::new(),
        tenant: None,
    }
}

fn executor(agent: &FakeAgent) -> A2AExecutor {
    A2AExecutor::builder(agent.clone()).build().unwrap()
}

/// The events of one run.
async fn events(executor: &A2AExecutor, context: ExecutorContext) -> Vec<StreamResponse> {
    use agent_framework_a2a::server::AgentExecutor as _;
    let events = all(executor.execute(context)).await;
    events.into_iter().map(Result::unwrap).collect()
}

/// The states of the task, in order.
fn states(events: &[StreamResponse]) -> Vec<TaskState> {
    let state = |event: &StreamResponse| match event {
        StreamResponse::StatusUpdate(update) => Some(update.status.state.clone()),
        _ => None,
    };
    events.iter().filter_map(state).collect()
}

/// The parts of the results, in order.
fn results(events: &[StreamResponse]) -> Vec<TaskArtifactUpdateEvent> {
    let result = |event: &StreamResponse| match event {
        StreamResponse::ArtifactUpdate(update) => Some(update.clone()),
        _ => None,
    };
    events.iter().filter_map(result).collect()
}

/// A text part as JSON.
fn text(part: &Part) -> Value {
    json!(part.as_text())
}

fn place() -> TaskPlace {
    TaskPlace {
        task_id: "task-123".to_owned(),
        context_id: "ctx-123".to_owned(),
    }
}
