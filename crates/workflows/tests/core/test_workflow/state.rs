//! The shared state between runs, and after a failure.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_workflows::{
    CheckpointStorage, Context, DataType, Executor, InMemoryCheckpointStorage, RunState, Workflow,
    WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::helpers::{TempFolder, shared, soon};

fn tracking(folder: &TempFolder) -> Workflow {
    let handler = |message: String, ctx: Context<String, Vec<String>>| async move {
        let key = "processed_messages";
        let mut messages: Vec<String> = ctx.get_state(key)?.unwrap_or_default();
        messages.push(message);
        ctx.set_state(key, &messages)?;
        ctx.output(messages);
        Ok(())
    };
    let executor = Executor::function("state_executor", handler).unwrap();
    let build = WorkflowBuilder::new(&executor).checkpoints(folder.storage());
    build.edge(&executor, &executor).build().unwrap()
}

#[tokio::test]
async fn test_workflow_multiple_runs_preserve_state() {
    let folder = TempFolder::new();
    let workflow = tracking(&folder);
    let mut wanted = Vec::new();
    for message in ["run1:message1", "run2:message2", "run3:message3"] {
        wanted.push(message.to_owned());
        let result = workflow.run(message.to_owned()).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
        assert_eq!(result.outputs::<Vec<String>>(), [wanted.clone()]);
    }
}

#[tokio::test]
async fn test_workflow_multiple_runs_no_state_collision_after_rebuild() {
    let folder = TempFolder::new();
    for message in ["run1:message1", "run2:message2"] {
        let run = tracking(&folder).run(message.to_owned());
        let outputs = run.await.unwrap().outputs::<Vec<String>>();
        assert_eq!(outputs, [[message]]);
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
struct Fail(bool);

impl WorkflowData for Fail {
    fn data_type() -> DataType {
        DataType::named("flaky_message")
    }
}

/// Changes the state and fails, or shows whether the change is there.
fn flaky(staged: &Arc<Notify>) -> Executor {
    let staged = Arc::clone(staged);
    let handler = move |message: Fail, ctx: Context<Fail, String>| {
        let staged = Arc::clone(&staged);
        async move {
            assert!(!ctx.has_state("secret"));
            if message.0 {
                ctx.set_state("secret", "leaked-from-failed-run")?;
                staged.notify_one();
                tokio::time::sleep(Duration::from_millis(10)).await;
                return Err("simulated transient failure".into());
            }
            ctx.output("ok".to_owned());
            Ok(())
        }
    };
    Executor::function("flaky", handler).unwrap()
}

/// Runs well, and the saved state does not have the key.
async fn runs_clean(workflow: &Workflow, key: &str, outputs: &[&str]) {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let run = workflow.run(Fail(false)).storage(shared(&storage));
    let result = soon(run.into_future()).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(result.outputs::<String>(), outputs);
    let saved = storage.latest(workflow.name()).await.unwrap().unwrap();
    assert!(!saved.state.contains_key(key));
}

#[tokio::test]
async fn test_workflow_discards_pending_state_after_failed_superstep() {
    let workflow = super::only(&flaky(&Arc::default()));
    let error = workflow.run(Fail(true)).await.unwrap_err();
    assert!(error.to_string().contains("simulated transient failure"));
    runs_clean(&workflow, "secret", &["ok"]).await;
}

#[tokio::test]
async fn test_workflow_discards_pending_state_after_fanout_failure() {
    let source = Executor::function("source", |message: Fail, ctx: Context<Fail>| async move {
        ctx.send(message);
        Ok(())
    });
    let source = source.unwrap();
    let started = Arc::new(Notify::new());
    let wait = Arc::clone(&started);
    let failing = Executor::function("failing_target", move |message: Fail, _: Context| {
        let wait = Arc::clone(&wait);
        async move {
            if message.0 {
                wait.notified().await;
                return Err("target A failed".into());
            }
            Ok(())
        }
    });
    let slow = Executor::function("slow_target", move |message: Fail, ctx: Context| {
        let started = Arc::clone(&started);
        async move {
            if message.0 {
                ctx.set_state("leak_key", "leaked_value")?;
                started.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(())
        }
    });
    let build = WorkflowBuilder::new(&source).fan_out(&source, [failing.unwrap(), slow.unwrap()]);
    let workflow = build.build().unwrap();
    let run = workflow.run(Fail(true)).into_future();
    let error = soon(run).await.unwrap_err();
    assert!(error.to_string().contains("target A failed"));
    runs_clean(&workflow, "leak_key", &[]).await;
}

#[tokio::test]
async fn test_workflow_discards_pending_state_on_cancellation() {
    let staged = Arc::new(Notify::new());
    let workflow = super::only(&flaky(&staged));
    let run = tokio::spawn(workflow.run(Fail(true)).into_future());
    soon(staged.notified()).await;
    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    runs_clean(&workflow, "secret", &["ok"]).await;
}
