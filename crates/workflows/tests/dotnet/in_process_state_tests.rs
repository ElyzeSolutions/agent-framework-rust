//! .NET: `InProcessStateTests.cs`.

use std::sync::{Arc, Mutex};

use agent_framework_workflows::{
    CheckpointStorage, Condition, Context, Executor, RunState, WorkflowBuilder,
};

use super::helpers::{done, storage};

/// One executor counts in the state, the other one reads the count, and both send a turn to each other. Gives the counts.
async fn play(storage: Option<Arc<dyn CheckpointStorage>>) -> Vec<i64> {
    let write = |turn: i64, ctx: Context<i64>| async move {
        let count: Option<i64> = ctx.get_state("count")?;
        ctx.set_state("count", count.map_or(0, |count| count + 1))?;
        ctx.send(turn + 1);
        Ok(())
    };
    let counts = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&counts);
    let read = move |turn: i64, ctx: Context<i64>| {
        let seen = Arc::clone(&seen);
        async move {
            let count: Option<i64> = ctx.get_state("count")?;
            seen.lock().unwrap().push(count.unwrap());
            ctx.send(turn + 1);
            Ok(())
        }
    };
    let writer = Executor::function("writer", write).unwrap();
    let reader = Executor::function("reader", read).unwrap();
    let more = || Condition::new("four turns", |turn: &i64| *turn < 4);
    let build = WorkflowBuilder::new(&writer)
        .edge_when(&writer, &reader, more())
        .edge_when(&reader, &writer, more());
    let mut run = build.build().unwrap().run(0_i64);
    if let Some(storage) = storage {
        run = run.storage(storage);
    }
    assert_eq!(done(run).await.final_state(), Some(RunState::Idle));
    let counts = counts.lock().unwrap();
    counts.clone()
}

#[tokio::test]
async fn in_process_run_state_should_persist_not_checkpointed_async() {
    assert_eq!(play(None).await, [0, 1]);
}

#[tokio::test]
async fn in_process_run_state_should_persist_checkpointed_async() {
    let storage = storage();
    assert_eq!(play(Some(Arc::clone(&storage))).await, [0, 1]);
}
