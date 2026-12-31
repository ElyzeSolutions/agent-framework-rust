//! `packages/a2a/tests/test_a2a_executor.py`.
//!
//! Python puts a whole message of the agent into a working status. The server of the Rust SDK keeps no message of an old status, and a
//! framework client does not show a working status in a stream. So the answer would be lost, and here a whole message is an artifact,
//! as in the .NET version.

use agent_framework_a2a::protocol::*;
use agent_framework_a2a::server::ExecutorContext;
use agent_framework_a2a::{A2AExecutor, TaskPlace};
use serde_json::{Value, json};

use crate::events::{context, events, executor, results, states};
use crate::fake_agent::{FakeAgent, all};

mod test_a2a_executor_cancel;
mod test_a2a_executor_execute;
mod test_a2a_executor_forwarded_kwargs;
mod test_a2a_executor_handle_events;
mod test_a2a_executor_initialization;
mod test_a2a_executor_integration;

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
