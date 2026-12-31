//! Rounds, events and the end of a run.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{
    CheckpointStorage, Context, Executor, InMemoryCheckpointStorage, RunState, Workflow,
    WorkflowBuilder, WorkflowCheckpoint, WorkflowEvent,
};
use futures_util::StreamExt as _;
use tokio::sync::Notify;

use super::super::test_workflow::{Approval, Question, counting_loop, only};
use super::{Number, number, passes, saved};
use crate::helpers::{named, read, shared, soon, states};
use crate::logs::logs_during;

#[test]
fn test_create_runner() {
    let workflow = counting_loop().build().unwrap();
    assert_eq!(workflow.status(), RunState::Idle);
    assert_eq!(workflow.last_checkpoint_id(), None);
}

#[tokio::test]
async fn test_runner_run_until_convergence() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = counting_loop()
        .checkpoints(shared(&storage))
        .build()
        .unwrap();
    let result = soon(workflow.run(number(0)).into_future()).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [10]);
    // The start and ten steps.
    let all = saved(&storage, workflow.name()).await;
    assert_eq!(all.last().unwrap().iteration_count, 11);
}

#[tokio::test]
async fn test_runner_run_until_convergence_not_completed() {
    let workflow = counting_loop().max_iterations(5).build().unwrap();
    let (events, error) = read(workflow.run(number(0)).stream()).await;
    let error = error.unwrap();
    assert_eq!(error.kind(), ErrorKind::WorkflowConvergence);
    let text = "Runner did not converge after 5 iterations.";
    assert!(error.message().contains(text), "{error}");
    assert!(!states(&events).contains(&RunState::Idle));
}

#[tokio::test]
async fn test_runner_run_iteration_preserves_message_order_per_edge_runner() {
    let source = Executor::function("source", |_: Number, ctx: Context<Number>| async move {
        (0..5).for_each(|data| ctx.send(number(data)));
        Ok(())
    });
    let source = source.unwrap();
    let received = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&received);
    let target = Executor::function("target", move |message: Number, _: Context| {
        let seen = Arc::clone(&seen);
        async move {
            // A later message must not overtake a slow one.
            for _ in message.data..5 {
                tokio::task::yield_now().await;
            }
            seen.lock().unwrap().push(message.data);
            Ok(())
        }
    });
    let build = WorkflowBuilder::new(&source).edge(&source, target.unwrap());
    build.build().unwrap().run(number(0)).await.unwrap();
    assert_eq!(*received.lock().unwrap(), [0, 1, 2, 3, 4]);
}

/// One executor that waits until the other one has worked. Gives the number of their calls.
fn waiting_pair() -> (Executor, Executor, Arc<AtomicUsize>) {
    let (probed, calls) = (Arc::new(Notify::new()), Arc::new(AtomicUsize::new(0)));
    let make = |id: &str, waits: bool| {
        let (probed, calls) = (Arc::clone(&probed), Arc::clone(&calls));
        let handler = move |_: Number, _: Context| {
            let probed = Arc::clone(&probed);
            calls.fetch_add(1, Ordering::SeqCst);
            async move {
                if waits {
                    probed.notified().await;
                } else {
                    probed.notify_one();
                }
                Ok(())
            }
        };
        Executor::function(id, handler).unwrap()
    };
    (make("blocking", true), make("probe", false), calls)
}

#[tokio::test]
async fn test_runner_run_iteration_delivers_different_edge_runners_concurrently() {
    let (blocking, probe, calls) = waiting_pair();
    let source = passes("source");
    let build = WorkflowBuilder::new(&source)
        .edge(&source, &blocking)
        .edge(&source, &probe);
    let run = build.build().unwrap().run(number(1));
    soon(run.into_future()).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn test_fanout_edge_runner_delivers_to_multiple_targets_concurrently() {
    let (blocking, probe, calls) = waiting_pair();
    let source = passes("source");
    let build = WorkflowBuilder::new(&source).fan_out(&source, [&blocking, &probe]);
    let run = build.build().unwrap().run(number(1));
    soon(run.into_future()).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn test_runner_run_until_convergence_runs_sequentially() {
    let workflow = counting_loop().build().unwrap();
    for _ in 0..2 {
        let result = workflow.run(number(0)).await.unwrap();
        assert_eq!(result.outputs::<i64>(), [10]);
    }
}

#[tokio::test]
async fn test_runner_accepts_new_run_after_previous_failure() {
    let workflow = counting_loop().max_iterations(2).build().unwrap();
    let error = workflow.run(number(0)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowConvergence);
    let error = workflow.run(number(0)).await.unwrap_err();
    assert!(!error.message().contains("already running"), "{error}");
}

#[tokio::test]
async fn test_runner_emits_runner_completion_for_agent_response_without_targets() {
    // Nobody takes the message, and that is no failure.
    let result = only(&passes("agent")).run(number(1)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(result.output_values().len(), 0);
}

#[tokio::test]
async fn test_runner_cancellation_stops_active_executor() {
    let counts: [Arc<AtomicUsize>; 2] = Default::default();
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let facts = (counts.clone(), Arc::clone(&entered), Arc::clone(&release));
    let slow = Executor::function("executor_b", move |_: Number, _: Context<Number>| {
        let (counts, entered, release) = facts.clone();
        async move {
            counts[0].fetch_add(1, Ordering::SeqCst);
            entered.notify_one();
            release.notified().await;
            counts[1].fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    });
    let first = passes("executor_a");
    let build = WorkflowBuilder::new(&first).edge(&first, slow.unwrap());
    let run = tokio::spawn(build.build().unwrap().run(number(0)).into_future());
    soon(entered.notified()).await;
    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    release.notify_one();
    tokio::task::yield_now().await;
    assert_eq!(counts[0].load(Ordering::SeqCst), 1);
    assert_eq!(counts[1].load(Ordering::SeqCst), 0);
}

/// Yields a text, and fails at this number.
fn fails_at(id: &str, bad: i64) -> Executor {
    let handler = move |message: Number, ctx: Context<Number, String>| async move {
        ctx.output(format!("before {}", message.data));
        if message.data == bad {
            return Err("Simulated executor failure".into());
        }
        ctx.send(number(message.data + 1));
        Ok(())
    };
    Executor::function(id, handler).unwrap()
}

/// Two such executors in a loop.
fn failing_loop(bad: i64) -> Workflow {
    let (a, b) = (fails_at("executor_a", bad), fails_at("executor_b", bad));
    let build = WorkflowBuilder::new(&a).edge(&a, &b).edge(&b, &a);
    build.build().unwrap()
}

#[tokio::test]
async fn test_runner_iteration_exception_drains_events() {
    let (events, error) = read(failing_loop(2).run(number(0)).stream()).await;
    let error = error.unwrap().to_string();
    assert!(error.contains("Simulated executor failure"), "{error}");
    assert_eq!(named(&events, "output").len(), 3);
    assert_eq!(named(&events, "executor_failed").len(), 1);
}

#[tokio::test]
async fn test_runner_drains_events_on_iteration_exception() {
    let (events, error) = read(failing_loop(0).run(number(0)).stream()).await;
    assert!(error.is_some());
    // The output before the failure still reaches the reader.
    assert_eq!(named(&events, "output").len(), 1);
}

#[test]
fn test_runner_completion_does_not_require_a_timer() {
    // This runtime has no timer. A use of one would panic.
    let runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = { runtime }.build().unwrap();
    let workflow = only(&passes("only"));
    let (events, error) = runtime.block_on(read(workflow.run(number(0)).stream()));
    assert!(error.is_none());
    let steps: Vec<&str> = events
        .iter()
        .map(WorkflowEvent::name)
        .filter(|name| name.starts_with("superstep"))
        .collect();
    let round = ["superstep_started", "superstep_completed"];
    // The message without a target needs a second round.
    assert_eq!(steps, [round, round].concat());
}

#[tokio::test]
async fn test_runner_streams_live_and_tail_events() {
    for fail in [false, true] {
        let release = Arc::new(Notify::new());
        let gate = Arc::clone(&release);
        let handler = move |_: Number, ctx: Context<(), String>| {
            let gate = Arc::clone(&gate);
            async move {
                ctx.output("live".to_owned());
                gate.notified().await;
                ctx.output("tail_1".to_owned());
                ctx.output("tail_2".to_owned());
                if fail {
                    return Err("iteration failed".into());
                }
                Ok(())
            }
        };
        let workflow = only(&Executor::function("test", handler).unwrap());
        let mut stream = workflow.run(number(0)).stream();
        let live = soon(async {
            loop {
                let event = stream.next().await.unwrap().unwrap();
                if let Some(output) = event
                    .output::<String>()
                    .filter(|_| event.name() == "output")
                {
                    return output;
                }
            }
        });
        assert_eq!(live.await, "live");
        release.notify_one();
        let (events, error) = soon(read(stream)).await;
        let outputs = named(&events, "output").into_iter();
        let outputs: Vec<String> = outputs.filter_map(WorkflowEvent::output).collect();
        assert_eq!(outputs, ["tail_1", "tail_2"]);
        assert_eq!(error.is_some(), fail);
    }
}

#[tokio::test]
async fn test_runner_stream_close_stops_active_iteration() {
    let alive = Arc::new(());
    let held = Arc::clone(&alive);
    let handler = move |_: Number, ctx: Context<(), String>| {
        let held = Arc::clone(&held);
        async move {
            ctx.output("live".to_owned());
            std::future::pending::<()>().await;
            drop(held);
            Ok(())
        }
    };
    let workflow = only(&Executor::function("test", handler).unwrap());
    let before = Arc::strong_count(&alive);
    let mut stream = workflow.run(number(0)).stream();
    soon(async { while stream.next().await.unwrap().unwrap().name() != "output" {} }).await;
    assert_eq!(Arc::strong_count(&alive), before + 1);
    drop(stream);
    assert_eq!(Arc::strong_count(&alive), before);
}

#[tokio::test]
async fn test_runner_reset_iteration_count() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    // One run needs eleven rounds, so two runs have room only when the count begins again.
    let build = counting_loop().max_iterations(12);
    let workflow = build.checkpoints(shared(&storage)).build().unwrap();
    for _ in 0..2 {
        workflow.run(number(0)).await.unwrap();
    }
    let all = saved(&storage, workflow.name()).await;
    let begins = all.iter().filter(|one| one.iteration_count == 0).count();
    assert_eq!(begins, 2);
}

/// Refuses to save.
struct Broken;

impl CheckpointStorage for Broken {
    fn save<'a>(&'a self, _: &'a WorkflowCheckpoint) -> BoxFuture<'a, Result<String>> {
        let error = Error::new(ErrorKind::Workflow, "Simulated checkpoint failure");
        Box::pin(async { Err(error) })
    }

    fn load<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<WorkflowCheckpoint>> {
        let error = Error::new(ErrorKind::InvalidValue, "Unexpected error");
        Box::pin(async { Err(error) })
    }

    fn list<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<WorkflowCheckpoint>>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn delete<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool>> {
        Box::pin(async { Ok(false) })
    }
}

#[tokio::test]
async fn test_runner_checkpoint_creation_failure() {
    let build = counting_loop().checkpoints(Arc::new(Broken));
    let workflow = build.build().unwrap();
    let (result, logs) = logs_during(workflow.run(number(0)).into_future()).await;
    assert_eq!(result.unwrap().outputs::<i64>(), [10]);
    let logs = logs.join("\n");
    assert!(logs.contains("Failed to create checkpoint"), "{logs}");
    assert_eq!(workflow.last_checkpoint_id(), None);
}

#[tokio::test]
async fn test_runner_restore_from_checkpoint_generic_exception() {
    let workflow = counting_loop().build().unwrap();
    let run = workflow.resume().checkpoint("some-id");
    let error = run.storage(Arc::new(Broken)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    let text = "Failed to restore from checkpoint";
    assert!(error.message().contains(text), "{error}");
}

#[tokio::test]
async fn test_runner_with_pre_loop_events() {
    let build = Executor::builder("test_executor").on(|_: Number, ctx: Context| async move {
        ctx.ask_with_id::<_, Approval>("request", Question { prompt: "?".into() });
        Ok(())
    });
    let build = build.on_cancel(|_, ctx| async move {
        ctx.output("pre-loop-output".to_owned());
        Ok(())
    });
    let workflow = only(&build.build().unwrap());
    workflow.run(number(0)).await.unwrap();
    let (events, _) = read(workflow.resume().cancel(["request"]).stream()).await;
    let outputs = named(&events, "output");
    assert_eq!(outputs.len(), 1);
    let output = outputs[0].output::<String>();
    assert_eq!(output.as_deref(), Some("pre-loop-output"));
}

#[tokio::test]
async fn test_runner_drains_straggler_events() {
    // 0, 1, 2, 3, and 4 fails: each round shows its output.
    let (events, _) = read(failing_loop(4).run(number(0)).stream()).await;
    let outputs = named(&events, "output").into_iter();
    let outputs: Vec<String> = outputs.filter_map(WorkflowEvent::output).collect();
    let wanted = ["before 0", "before 1", "before 2", "before 3", "before 4"];
    assert_eq!(outputs, wanted);
}

#[tokio::test]
async fn test_runner_drains_straggler_events_at_iteration_end() {
    let handler = |message: Number, ctx: Context<Number, i64>| async move {
        if message.data < 3 {
            ctx.send(number(message.data + 1));
        }
        // The last thing that the executor does.
        ctx.output(message.data);
        Ok(())
    };
    let one = Executor::function("executor_a", handler).unwrap();
    let build = WorkflowBuilder::new(&one).edge(&one, &one);
    let (events, _) = read(build.build().unwrap().run(number(0)).stream()).await;
    let names: Vec<&str> = events
        .iter()
        .map(WorkflowEvent::name)
        .filter(|name| ["output", "superstep_completed"].contains(name))
        .collect();
    // Each output comes before the end of its round.
    assert_eq!(names, ["output", "superstep_completed"].repeat(4));
}

#[tokio::test]
async fn test_runner_creates_exactly_one_checkpoint_per_superstep() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = counting_loop().checkpoints(shared(&storage));
    let workflow = build.build().unwrap();
    let result = workflow.run(number(0)).await.unwrap();
    let rounds = named(result.events(), "superstep_completed").len();
    let all = saved(&storage, workflow.name()).await;
    let counts: Vec<usize> = all.iter().map(|one| one.iteration_count).collect();
    // The first one holds the input.
    assert_eq!(counts, (0..=rounds).collect::<Vec<_>>());
    assert_eq!(all[0].previous_checkpoint_id, None);
    for pair in all.windows(2) {
        let previous = pair[1].previous_checkpoint_id.as_deref();
        assert_eq!(previous, Some(&*pair[0].checkpoint_id));
    }
}
