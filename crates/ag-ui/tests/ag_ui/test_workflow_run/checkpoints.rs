//! Checkpoints: which one a pause names, and how a run goes on from it.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_ag_ui::AgUiWorkflow;
use agent_framework_core::types::JsonMap;
use agent_framework_workflows::{
    CheckpointStorage as _, ExecutorBuilder, InMemoryCheckpointStorage, Workflow, WorkflowBuilder,
    WorkflowCheckpoint,
};

use crate::support::workflow::{
    Open, alone, answers, checkpoint_in, checkpoints, decision, from_checkpoint, go, refund, run,
    run_unnamed, starts, storage, texts,
};
use crate::support::*;

fn kept(executor: ExecutorBuilder, storage: &Arc<InMemoryCheckpointStorage>) -> Workflow {
    let executor = executor.build().unwrap();
    let storage = Arc::<InMemoryCheckpointStorage>::clone(storage);
    let workflow = WorkflowBuilder::new(&executor).checkpoints(storage);
    workflow.name("approvals").build().unwrap()
}

fn asks_text() -> ExecutorBuilder {
    starts("approval_executor", |ctx| async move {
        ctx.ask_with_id::<_, String>("req-1", "need-input".to_owned());
        Ok(())
    })
    .on_answer(|_: String, answer: String, ctx: Open| async move {
        ctx.output(format!("got:{answer}"));
        Ok(())
    })
}

/// The answer must be there after a restart, so it gets a new workflow with the same storage.
fn restarted(storage: &Arc<InMemoryCheckpointStorage>) -> AgUiWorkflow {
    let storage = Arc::<InMemoryCheckpointStorage>::clone(storage);
    let executor = refund().build().unwrap();
    let workflow = WorkflowBuilder::new(&executor).name("approvals");
    AgUiWorkflow::new(workflow.build().unwrap()).checkpoints(storage)
}

#[tokio::test]
async fn test_attach_checkpoint_id_to_interrupts_setdefault() {
    let without = go(&AgUiWorkflow::new(alone(refund()))).await;
    let marks = &interrupts_in(&without)[0]["metadata"]["agent_framework"];
    assert!(!has(marks, "checkpoint_id"));
    let kind = marks["type"].clone();

    let storage = storage();
    let workflow = kept(refund(), &storage);
    let with = go(&AgUiWorkflow::new(workflow.clone())).await;
    let marks = &interrupts_in(&with)[0]["metadata"]["agent_framework"];
    assert_eq!(marks["type"], kind);
    let last = checkpoints(&storage, &workflow).await.pop();
    assert_eq!(marks["checkpoint_id"], json!(last));
}

#[tokio::test]
async fn test_pause_checkpoint_id_ignores_competing_shared_latest() {
    let storage = storage();
    let workflow = kept(refund(), &storage);
    // A newer checkpoint of somebody else, without this question.
    let mut competing = WorkflowCheckpoint::new(workflow.name(), "competing");
    competing.timestamp = "9999-01-01T00:00:00+00:00".to_owned();
    storage.save(&competing).await.unwrap();

    let events = go(&AgUiWorkflow::new(workflow.clone())).await;
    let pause_id = checkpoint_in(&events);
    let pause_id = pause_id.as_str().expect("a checkpoint");
    let latest = checkpoints(&storage, &workflow).await.pop();
    assert_eq!(latest.as_deref(), Some(competing.checkpoint_id.as_str()));
    assert_ne!(pause_id, competing.checkpoint_id);
    let pause = storage.load(pause_id).await.unwrap();
    assert!(pause.pending_request_info_events.contains_key("approval-1"));
}

#[tokio::test]
async fn test_builder_checkpoint_storage_attaches_id_without_run_arg() {
    let storage = storage();
    let workflow = kept(refund(), &storage);
    let events = go(&AgUiWorkflow::new(workflow.clone())).await;
    let known = checkpoints(&storage, &workflow).await;
    assert_eq!(checkpoint_in(&events), json!(known.last().unwrap()));
}

#[tokio::test]
async fn test_builder_checkpoint_storage_resume_round_trips_without_agui_storage() {
    let screen = AgUiWorkflow::new(kept(asks_text(), &storage()));
    let pause_id = checkpoint_in(&go(&screen).await);
    let answer = from_checkpoint(answers(&json!("req-1"), &json!("ok")), &pause_id);
    let events = run(&screen, &answer).await;
    no_error(&events);
    assert!(types(&events).contains(&"RUN_FINISHED".to_owned()));
    assert!(texts(&events).contains("got:ok"));
}

/// A run without a storage must not name the checkpoint of an earlier run.
#[tokio::test]
async fn test_resolve_pause_checkpoint_id_is_run_scoped_without_storage() {
    let workflow = alone(asks_text());
    let first = AgUiWorkflow::new(workflow.clone()).checkpoints(storage());
    let old = checkpoint_in(&go(&first).await);
    assert!(old.is_string());

    let second = AgUiWorkflow::new(workflow.clone());
    no_error(&run_unnamed(&second, &answers(&json!("req-1"), &json!("ok"))).await);
    assert_eq!(json!(workflow.last_checkpoint_id()), old);
    assert_eq!(checkpoint_in(&go(&second).await), Value::Null);
}

#[tokio::test]
async fn test_workflow_run_resume_content_response_after_checkpoint_restore() {
    let storage = storage();
    let workflow = kept(refund(), &storage);
    let first = go(&AgUiWorkflow::new(workflow.clone())).await;
    no_error(&first);
    let known = checkpoints(&storage, &workflow).await;
    let checkpoint = json!(known.last().expect("a checkpoint of the pause"));
    assert_eq!(checkpoint_in(&first), checkpoint);

    let answer = answers(&json!("approval-1"), &decision(&first, true));
    let screen = restarted(&storage);
    let events = run(&screen, &from_checkpoint(answer, &checkpoint)).await;
    no_error(&events);
    assert!(texts(&events).contains("approved"));
}

#[tokio::test]
async fn test_workflow_run_resume_restores_checkpoint_exactly_once() {
    let storage = storage();
    let saving = refund().on_save(|| async { Ok(JsonMap::new()) });
    let first = go(&AgUiWorkflow::new(kept(saving, &storage))).await;
    no_error(&first);

    let count = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&count);
    // An executor that saves nothing has nothing to restore.
    let counting = refund().on_save(|| async { Ok(JsonMap::new()) });
    let counting = counting.on_restore(move |_| {
        seen.fetch_add(1, Ordering::Relaxed);
        async { Ok(()) }
    });
    let resumed = AgUiWorkflow::new(kept(counting, &storage));
    let answer = answers(&json!("approval-1"), &decision(&first, true));
    let answer = from_checkpoint(answer, &checkpoint_in(&first));
    no_error(&run(&resumed, &answer).await);
    assert_eq!(count.load(Ordering::Relaxed), 1);
}
