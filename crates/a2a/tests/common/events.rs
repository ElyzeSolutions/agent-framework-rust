//! The events of an executor without a server.

use agent_framework_a2a::A2AExecutor;
use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::ExecutorContext;

use crate::fake_agent::{FakeAgent, all};

/// The request of a server with a task that it knows.
pub fn context(text: &str) -> ExecutorContext {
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

/// The executor of an agent, with the usual settings.
pub fn executor(agent: &FakeAgent) -> A2AExecutor {
    A2AExecutor::builder(agent.clone()).build().unwrap()
}

/// The events of one run.
pub async fn events(executor: &A2AExecutor, context: ExecutorContext) -> Vec<StreamResponse> {
    use agent_framework_a2a::server::AgentExecutor as _;
    let events = all(executor.execute(context)).await;
    events.into_iter().map(Result::unwrap).collect()
}

/// The states of the task, in order.
pub fn states(events: &[StreamResponse]) -> Vec<TaskState> {
    let state = |event: &StreamResponse| match event {
        StreamResponse::StatusUpdate(update) => Some(update.status.state.clone()),
        _ => None,
    };
    events.iter().filter_map(state).collect()
}

/// The parts of the results, in order.
pub fn results(events: &[StreamResponse]) -> Vec<TaskArtifactUpdateEvent> {
    let result = |event: &StreamResponse| match event {
        StreamResponse::ArtifactUpdate(update) => Some(update.clone()),
        _ => None,
    };
    events.iter().filter_map(result).collect()
}
