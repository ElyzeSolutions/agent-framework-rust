//! Python: `core/tests/workflow/test_runner.py`. The runner is a part of the workflow here, so the tests run workflows.

mod buffers;
mod restore;
mod rounds;

use std::sync::{Arc, Mutex};

use agent_framework_workflows::{
    CheckpointStorage, Context, Executor, InMemoryCheckpointStorage, WorkflowCheckpoint,
};

use super::test_workflow::{Number, number};

/// All checkpoints in the order of their rounds.
async fn saved(storage: &InMemoryCheckpointStorage, name: &str) -> Vec<WorkflowCheckpoint> {
    let mut all = storage.list(name).await.unwrap();
    all.sort_by_key(|one| one.iteration_count);
    all
}

type Batches = Arc<Mutex<Vec<Vec<i64>>>>;

/// Writes down each batch of a fan-in.
fn collector(id: &str) -> (Executor, Batches) {
    let batches = Batches::default();
    let shared = Arc::clone(&batches);
    let handler = move |messages: Vec<Number>, _: Context| {
        let batch = messages.iter().map(|one| one.data).collect();
        shared.lock().unwrap().push(batch);
        async { Ok(()) }
    };
    (Executor::function(id, handler).unwrap(), batches)
}

/// Sends its message on.
fn passes(id: &str) -> Executor {
    let handler = |message: Number, ctx: Context<Number>| async move {
        ctx.send(message);
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}
