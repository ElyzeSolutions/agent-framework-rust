//! The scheduler in memory, the worker, and the same work on an emulator.

pub mod emulator;
mod entities;
mod orchestrations;

use std::future::ready;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_durable::backend::{EntitySignal, OrchestrationInfo, RunPhase};
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::worker::{EntityCall, EntityReply, Fault, StateWrite};
use agent_framework_durable::{Backend, MemoryHub, RunningWorker, Tasks, Worker};
use agent_framework_testkit::in_time;
use serde_json::{Value, json};

type Reply = BoxFuture<'static, Result<EntityReply, Fault>>;

/// Adds the input to the state. `fail` fails, `panic` panics, `delete` removes the state.
#[expect(
    clippy::needless_pass_by_value,
    reason = "a handler gets its call by value"
)]
fn counter(call: EntityCall) -> Reply {
    let old = call.state.as_deref();
    let old: i64 = old.map_or(0, |text| serde_json::from_str(text).unwrap());
    let input = call.input.as_ref().and_then(Value::as_i64).unwrap_or(0);
    let state = match call.operation.as_str() {
        "add" => StateWrite::Replace((old + input).to_string()),
        "delete" => StateWrite::Delete,
        "fail" => {
            let error = Error::new(ErrorKind::Other, "no");
            return Box::pin(ready(Err(Fault::Failed(error))));
        }
        _ => panic!("the test wants a panic"),
    };
    Box::pin(ready(Ok(EntityReply {
        state,
        result: Some(json!(old + input)),
        ..EntityReply::default()
    })))
}

fn counters() -> Arc<Tasks> {
    let mut tasks = Tasks::new();
    tasks.entity("Counter", counter).unwrap();
    Arc::new(tasks)
}

fn id(key: &str) -> EntityId {
    EntityId::python("counter", key).unwrap()
}

fn signal(key: &str, operation: &str, input: i64) -> EntitySignal {
    EntitySignal::new(id(key), operation, Some(json!(input)))
}

fn start(hub: &MemoryHub, tasks: Arc<Tasks>) -> RunningWorker {
    Worker::default().start_in_memory(hub, tasks).unwrap()
}

/// Waits until the state of the entity is this text.
async fn until_state(backend: &dyn Backend, key: &str, wanted: Option<&str>) {
    in_time(async {
        while backend.entity(&id(key)).await.unwrap().as_deref() != wanted {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
}

/// Waits until the orchestration is where the test wants it.
async fn until(
    backend: &dyn Backend,
    run: &str,
    is_there: impl Fn(&OrchestrationInfo) -> bool,
) -> OrchestrationInfo {
    in_time(async {
        loop {
            if let Some(state) = backend.run(run).await.unwrap()
                && is_there(&state)
            {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
}

async fn until_end(backend: &dyn Backend, run: &str) -> OrchestrationInfo {
    until(backend, run, |state| state.phase.is_final()).await
}

async fn until_status(backend: &dyn Backend, run: &str, status: Value) -> OrchestrationInfo {
    let state = until(backend, run, |state| state.status.as_ref() == Some(&status)).await;
    assert_eq!(state.phase, RunPhase::Running);
    state
}
