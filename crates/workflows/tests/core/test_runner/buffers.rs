//! What a fan-in keeps between rounds, and work that is left behind.

use std::sync::Arc;

use agent_framework_workflows::{
    Context, Executor, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
};
use tokio::sync::Notify;

use super::{Batches, Number, collector, number, passes, saved};
use crate::helpers::{shared, soon};

const EDGE_STATE: &str = "_edge_state";

/// The input goes to `source_a` when it is odd, to `source_b` when it is even, and to nobody when it is zero.
fn fan_in() -> (Workflow, Batches) {
    let start = Executor::function(
        "start",
        |message: Number, ctx: Context<Number>| async move {
            match message.data {
                0 => {}
                odd if odd % 2 == 1 => ctx.send_to("source_a", message),
                _ => ctx.send_to("source_b", message),
            }
            Ok(())
        },
    );
    let start = start.unwrap();
    let (a, b) = (passes("source_a"), passes("source_b"));
    let (target, batches) = collector("target");
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &a)
        .edge(&start, &b)
        .fan_in([&a, &b], &target);
    (build.build().unwrap(), batches)
}

fn nothing() -> Vec<Vec<i64>> {
    Vec::new()
}

#[tokio::test]
async fn test_edge_runner_state_key_distinguishes_ids_containing_separators() {
    let ids = ["a", "b->t,c", "a->t,b", "c"];
    let start = Executor::function(
        "start",
        |message: Number, ctx: Context<Number>| async move {
            ctx.send_to("a", message.clone());
            ctx.send_to("c", message);
            Ok(())
        },
    );
    let start = start.unwrap();
    let sources = ids.map(passes);
    let (target, _) = collector("t");
    let mut build = WorkflowBuilder::new(&start);
    for source in &sources {
        build = build.edge(&start, source);
    }
    let [a, b, c, d] = &sources;
    let build = build.fan_in([a, b], &target).fan_in([c, d], &target);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build.checkpoints(shared(&storage)).build().unwrap();
    workflow.run(number(1)).await.unwrap();
    // Both fan-ins hold one message, and no one takes the place of the other.
    let all = saved(&storage, workflow.name()).await;
    let edges = &all.last().unwrap().state[EDGE_STATE];
    assert_eq!(edges.as_object().unwrap().len(), 2);
}

#[tokio::test]
async fn test_runner_checkpoint_roundtrips_partially_filled_fan_in_buffer() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let (first, batches) = fan_in();
    let run = first.run(number(1)).storage(shared(&storage));
    run.await.unwrap();
    assert_eq!(*batches.lock().unwrap(), nothing());
    let all = saved(&storage, first.name()).await;
    assert!(all.last().unwrap().state.contains_key(EDGE_STATE));

    let (second, batches) = fan_in();
    let run = second
        .resume()
        .checkpoint(first.last_checkpoint_id().unwrap());
    run.storage(storage).await.unwrap();
    second.run(number(2)).await.unwrap();
    assert_eq!(*batches.lock().unwrap(), [[1, 2]]);
}

#[tokio::test]
async fn test_runner_restore_clears_fan_in_buffer_left_by_an_interrupted_run() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let (workflow, batches) = fan_in();
    let run = workflow.run(number(0)).storage(shared(&storage));
    run.await.unwrap();
    let clean = workflow.last_checkpoint_id().unwrap();
    let all = saved(&storage, workflow.name()).await;
    assert!(!all.last().unwrap().state.contains_key(EDGE_STATE));

    workflow.run(number(3)).await.unwrap();
    let run = workflow.resume().checkpoint(clean).storage(storage);
    run.await.unwrap();
    workflow.run(number(1)).await.unwrap();
    workflow.run(number(2)).await.unwrap();
    assert_eq!(*batches.lock().unwrap(), [[1, 2]]);
}

/// Leaves a task behind that sends a message after the end of its handler. Fails when `fails` is set.
fn leaves_a_task(id: &str, release: &Arc<Notify>, sent: &Arc<Notify>, fails: bool) -> Executor {
    let gates = (Arc::clone(release), Arc::clone(sent));
    let handler = move |message: Number, ctx: Context<Number>| {
        let (release, sent) = gates.clone();
        async move {
            if message.data != 99 {
                ctx.send(message);
                return Ok(());
            }
            let left = ctx.clone();
            tokio::spawn(async move {
                release.notified().await;
                left.send(number(999));
                sent.notify_one();
            });
            if fails {
                return Err("delivery failed".into());
            }
            std::future::pending().await
        }
    };
    Executor::function(id, handler).unwrap()
}

#[tokio::test]
async fn test_runner_orphaned_delivery_cannot_repopulate_a_restored_fan_in_buffer() {
    let (release, sent) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let start = passes("start");
    let a = passes("source_a");
    let b = leaves_a_task("source_b", &release, &sent, true);
    let (target, batches) = collector("target");
    let build = WorkflowBuilder::new(&start)
        .fan_out(&start, [&a, &b])
        .fan_in([&a, &b], &target);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build.checkpoints(shared(&storage)).build().unwrap();
    workflow.run(number(1)).await.unwrap();
    let clean = workflow.last_checkpoint_id().unwrap();
    assert_eq!(batches.lock().unwrap().pop(), Some(vec![1, 1]));

    let error = workflow.run(number(99)).await.unwrap_err();
    assert!(error.to_string().contains("delivery failed"));
    workflow.resume().checkpoint(clean).await.unwrap();
    release.notify_one();
    soon(sent.notified()).await;
    workflow.run(number(2)).await.unwrap();
    assert_eq!(*batches.lock().unwrap(), [[2, 2]]);
}

#[tokio::test]
async fn test_runner_orphaned_fan_out_target_cannot_repopulate_a_restored_message_queue() {
    let (release, sent) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let start = passes("source");
    let failing = Executor::function("target1", |message: Number, _: Context| async move {
        if message.data == 99 {
            // The other target has started when this one fails.
            tokio::task::yield_now().await;
            return Err("target1 failed".into());
        }
        Ok(())
    });
    let blocking = leaves_a_task("target2", &release, &sent, false);
    let build = WorkflowBuilder::new(&start).fan_out(&start, [&failing.unwrap(), &blocking]);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build.checkpoints(shared(&storage)).build().unwrap();
    workflow.run(number(1)).await.unwrap();
    let clean = workflow.last_checkpoint_id().unwrap();

    let run = workflow.run(number(99)).into_future();
    let error = soon(run).await.unwrap_err();
    assert!(error.to_string().contains("target1 failed"));
    workflow.resume().checkpoint(clean).await.unwrap();
    release.notify_one();
    soon(sent.notified()).await;
    // A message that came back would refuse this run.
    workflow.run(number(2)).await.unwrap();
}
