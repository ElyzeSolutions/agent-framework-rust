//! Checkpoints of a workflow with more than one round.

use agent_framework_ag_ui::MemorySnapshots;
use agent_framework_ag_ui::{AgUiWorkflow, RunContext};
use agent_framework_workflows::InMemoryCheckpointStorage;
use agent_framework_workflows::{Context, Executor, Workflow, WorkflowBuilder};
use std::sync::Arc;

use super::{By, OWNER, Storage, store};
use crate::support::workflow::{checkpoints, from_checkpoint, starts, storage, texts, try_run};
use crate::support::*;

const IN_THREAD: By = By(None, Some("thread-cp"));

/// `_build_multi_superstep_workflow`
fn three_rounds(storage: Option<&Storage>) -> Workflow {
    let start = starts("start", |ctx| async move {
        ctx.send_to("middle", "hello".to_owned());
        Ok(())
    });
    let start = start.build().unwrap();
    let middle = |text: String, ctx: Context<String>| async move {
        ctx.send_to("finish", format!("{text}-processed"));
        Ok(())
    };
    let middle = Executor::function("middle", middle).unwrap();
    let finish = |text: String, ctx: Context<(), String>| async move {
        ctx.output(format!("{text}-done"));
        Ok(())
    };
    let finish = Executor::function("finish", finish).unwrap();
    let workflow = WorkflowBuilder::new(&start)
        .edge(&start, &middle)
        .edge(&middle, &finish);
    let workflow = match storage {
        Some(storage) => workflow.checkpoints(Arc::<InMemoryCheckpointStorage>::clone(storage)),
        None => workflow,
    };
    workflow.build().unwrap()
}

/// Runs the workflow one time, and gives the first checkpoint of the run.
async fn first_checkpoint(
    runner: &AgUiWorkflow,
    workflow: &Workflow,
    storage: &Storage,
    by: By,
) -> Value {
    no_error(&by.start(runner).await);
    let all = checkpoints(storage, workflow).await;
    json!(all.first().expect("a checkpoint"))
}

/// From the first checkpoint the last rounds run again, and give their output again.
fn has_run_again(events: &Value) {
    no_error(events);
    has_type(events, "RUN_STARTED");
    has_type(events, "RUN_FINISHED");
    assert_eq!(texts(events), "hello-processed-done");
}

#[tokio::test]
async fn test_workflow_run_creates_checkpoints_via_constructor_storage() {
    let storage = storage();
    let workflow = three_rounds(None);
    let runner = AgUiWorkflow::new(workflow.clone())
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    let events = IN_THREAD.start(&runner).await;
    bookends(&events);
    no_error(&events);
    assert!(checkpoints(&storage, &workflow).await.len() >= 2);
}

#[tokio::test]
async fn test_workflow_run_resumes_from_checkpoint_id() {
    let storage = storage();
    let workflow = three_rounds(Some(&storage));
    let runner = AgUiWorkflow::new(workflow.clone())
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    let id = first_checkpoint(&runner, &workflow, &storage, IN_THREAD).await;
    let input = from_checkpoint(json!({"messages": []}), &id);
    has_run_again(&IN_THREAD.send(&runner, &input).await);
}

#[tokio::test]
async fn test_workflow_run_reads_checkpoint_id_from_camelcase_forwarded_props() {
    let storage = storage();
    let workflow = three_rounds(Some(&storage));
    let runner = AgUiWorkflow::new(workflow.clone())
        .checkpoints(Arc::<InMemoryCheckpointStorage>::clone(&storage));
    let id = first_checkpoint(&runner, &workflow, &storage, IN_THREAD).await;
    let input = json!({"messages": [], "forwardedProps": {"checkpointId": id}});
    has_run_again(&IN_THREAD.send(&runner, &input).await);
}

#[tokio::test]
async fn test_workflow_resume_without_checkpoint_storage_raises() {
    let runner = AgUiWorkflow::new(three_rounds(None));
    let input = from_checkpoint(json!({"messages": []}), &json!("some-checkpoint"));
    let (_, error) = try_run(&runner, &input, RunContext::new()).await;
    let error = error.expect("an error").to_string();
    assert!(error.contains("requires a checkpoint storage"), "{error}");
}

#[tokio::test]
async fn test_workflow_wrapper_resumes_builder_storage_without_agui_storage() {
    let storage = storage();
    let workflow = three_rounds(Some(&storage));
    let runner = AgUiWorkflow::new(workflow.clone());
    let id = first_checkpoint(&runner, &workflow, &storage, IN_THREAD).await;
    let input = from_checkpoint(json!({"messages": []}), &id);
    has_run_again(&IN_THREAD.send(&runner, &input).await);
}

#[tokio::test]
async fn test_workflow_run_without_checkpointing_is_unchanged() {
    let runner = AgUiWorkflow::new(three_rounds(None));
    has_run_again(&IN_THREAD.start(&runner).await);
}

#[tokio::test]
async fn test_workflow_checkpoint_only_resume_preserves_thread_snapshot() {
    let (storage, store) = (storage(), store());
    let workflow = three_rounds(Some(&storage));
    let runner =
        AgUiWorkflow::new(workflow.clone()).shared_snapshots(Arc::<MemorySnapshots>::clone(&store));
    let id = first_checkpoint(&runner, &workflow, &storage, OWNER).await;
    let before = json!([
        {"id": "user-1", "role": "user", "content": "First question"},
        {"id": "assistant-1", "role": "assistant", "content": "Earlier reply"},
    ]);
    keep(&*store, "scope-a", "thread-a", &json!({"messages": before})).await;

    let input = from_checkpoint(json!({"messages": []}), &id);
    has_run_again(&OWNER.send(&runner, &input).await);
    let kept = kept(&*store, "scope-a", "thread-a").await;
    let expected = ["First question", "Earlier reply", "hello-processed-done"];
    assert_eq!(each(&kept["messages"], "content"), json!(expected));
}
