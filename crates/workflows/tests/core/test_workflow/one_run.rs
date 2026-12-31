//! One run at a time, and the parameters of a run.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_workflows::{Context, Executor, RunState};
use futures_util::StreamExt as _;
use tokio::sync::Notify;

use super::{Number, increment, number, only, simple_loop};
use crate::helpers::{read, soon, states};

const BUSY: &str =
    "Workflow is already running; concurrent runs are not allowed on the same instance.";

fn is_busy(error: &Error) {
    assert_eq!(error.kind(), ErrorKind::Workflow);
    assert_eq!(error.message(), BUSY);
}

#[tokio::test]
async fn test_workflow_concurrent_execution_prevention() {
    let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
    let gates = (Arc::clone(&started), Arc::clone(&release));
    let handler = move |message: Number, ctx: Context<Number, i64>| {
        let (started, release) = gates.clone();
        async move {
            started.notify_one();
            release.notified().await;
            ctx.output(message.data);
            Ok(())
        }
    };
    let workflow = only(&Executor::function("gated_executor", handler).unwrap());
    let first = tokio::spawn(workflow.run(number(0)).into_future());
    soon(started.notified()).await;
    is_busy(&workflow.run(number(0)).await.unwrap_err());
    release.notify_one();
    let result = soon(first).await.unwrap().unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));

    release.notify_one();
    let result = soon(workflow.run(number(0)).into_future()).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_workflow_concurrent_execution_prevention_streaming() {
    let workflow = only(&increment("slow_executor", 3, 1));
    let mut stream = workflow.run(number(0)).stream();
    stream.next().await.unwrap().unwrap();
    // The reader is slow, and the run is not over.
    is_busy(&workflow.run(number(0)).await.unwrap_err());
    let (events, error) = soon(read(stream)).await;
    assert!(error.is_none());
    assert_eq!(states(&events).last(), Some(&RunState::Idle));
    let result = workflow.run(number(0)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_workflow_concurrent_execution_prevention_mixed_methods() {
    let workflow = only(&increment("slow_executor", 3, 1));
    let mut stream = workflow.run(number(0)).stream();
    let (seen, wait) = (Arc::new(Notify::new()), Duration::from_millis(5));
    let first = Arc::clone(&seen);
    let reader = tokio::spawn(async move {
        while let Some(event) = stream.next().await {
            event.unwrap();
            first.notify_one();
            tokio::time::sleep(wait).await;
        }
    });
    soon(seen.notified()).await;
    is_busy(&workflow.run(number(0)).await.unwrap_err());
    let (events, error) = read(workflow.run(number(0)).stream()).await;
    assert_eq!(events.len(), 0);
    is_busy(&error.unwrap());
    soon(reader).await.unwrap();
    let result = workflow.run(number(0)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_workflow_sequential_runs_after_completion() {
    let workflow = only(&increment("seq_executor", 3, 1));
    for _ in 0..2 {
        let result = workflow.run(number(0)).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
    }
    let (events, _) = read(workflow.run(number(0)).stream()).await;
    assert!(states(&events).contains(&RunState::Idle));
    let result = workflow.run(number(0)).stream().finish().await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    let result = workflow.run(number(0)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
}

/// A failed round leaves the messages of the executors that worked well.
#[tokio::test]
async fn test_workflow_run_inflight_messages_guard() {
    let fails = Executor::function("fails", |_: String, ctx: Context<String>| async move {
        ctx.send("left over".to_owned());
        Err("broken".into())
    });
    let workflow = only(&fails.unwrap());
    workflow.run("one".to_owned()).await.unwrap_err();
    let text = "in-flight executor messages";
    let error = workflow.run("two".to_owned()).await.unwrap_err();
    assert!(error.message().contains(text), "{error}");
    let (_, error) = read(workflow.run("three".to_owned()).stream()).await;
    assert!(error.unwrap().message().contains(text));
}

#[tokio::test]
async fn test_workflow_run_parameter_validation() {
    let workflow = simple_loop().build().unwrap();
    let message = || workflow.run("test".to_owned());
    let result = message().await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));

    let both = "Cannot provide both a message and a checkpoint";
    let nothing = "Must provide at least one of";
    for (text, run) in [
        (both, message().checkpoint("some-checkpoint")),
        (nothing, workflow.resume()),
    ] {
        let error = run.await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(text), "{error}");
    }
    for (text, run) in [
        (both, message().checkpoint("some-checkpoint")),
        (nothing, workflow.resume()),
    ] {
        let (events, error) = read(run.stream()).await;
        assert_eq!(events.len(), 0);
        assert!(error.unwrap().message().contains(text));
    }
}

#[tokio::test]
async fn test_workflow_run_stream_parameter_validation() {
    let workflow = simple_loop().build().unwrap();
    let (events, error) = read(workflow.run("test".to_owned()).stream()).await;
    assert!(error.is_none());
    assert!(states(&events).contains(&RunState::Idle));
}
