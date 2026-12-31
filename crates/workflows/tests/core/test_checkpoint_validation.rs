//! Python: `core/tests/workflow/test_checkpoint_validation.py`.

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, RunState, SubWorkflow,
    Workflow, WorkflowBuilder,
};

use crate::helpers::{output_executor, shared};

/// Two executors. The second one has this id.
fn build(storage: &Arc<InMemoryCheckpointStorage>, finish: &str) -> Workflow {
    let start = Executor::function("start", |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    });
    let start = start.unwrap();
    let build = WorkflowBuilder::new(&start).edge(&start, output_executor(finish));
    build.checkpoints(shared(storage)).build().unwrap()
}

#[tokio::test]
async fn test_resume_fails_when_graph_mismatch() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build(&storage, "finish");
    workflow.run("hello".to_owned()).await.unwrap();
    for saved in storage.list(workflow.name()).await.unwrap() {
        let run = build(&storage, "finish_alt").resume();
        let error = run.checkpoint(saved.checkpoint_id).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
        assert!(error.message().contains("Workflow graph has changed"));
    }
}

#[tokio::test]
async fn test_resume_succeeds_when_graph_matches() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build(&storage, "finish");
    workflow.run("hello".to_owned()).await.unwrap();
    for saved in storage.list(workflow.name()).await.unwrap() {
        let run = build(&storage, "finish").resume();
        let result = run.checkpoint(saved.checkpoint_id).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
    }
}

/// Like [`build`], with an inner workflow in the middle. Its last executor has this id.
fn build_nested(storage: &Arc<InMemoryCheckpointStorage>, inner_finish: &str) -> Workflow {
    let send = |text: String, ctx: Context<String>| async move {
        ctx.send(text);
        Ok(())
    };
    let inner = Executor::function("sub_start", send).unwrap();
    let inner = WorkflowBuilder::new(&inner).edge(&inner, output_executor(inner_finish));
    let inner = SubWorkflow::new("sub_wf", &inner.build().unwrap()).direct_output();
    let inner = inner.build().unwrap();
    let start = Executor::function("start", send).unwrap();
    let build = WorkflowBuilder::new(&start)
        .edge(&start, &inner)
        .edge(&inner, output_executor("finish"));
    build.checkpoints(shared(storage)).build().unwrap()
}

#[tokio::test]
async fn test_resume_succeeds_when_sub_workflow_matches() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build_nested(&storage, "sub_finish");
    workflow.run("hello".to_owned()).await.unwrap();
    for saved in storage.list(workflow.name()).await.unwrap() {
        let run = build_nested(&storage, "sub_finish").resume();
        let result = run.checkpoint(saved.checkpoint_id).await.unwrap();
        assert_eq!(result.final_state(), Some(RunState::Idle));
    }
}

#[tokio::test]
async fn test_resume_fails_when_sub_workflow_changes() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = build_nested(&storage, "sub_finish");
    workflow.run("hello".to_owned()).await.unwrap();
    for saved in storage.list(workflow.name()).await.unwrap() {
        let run = build_nested(&storage, "sub_finish_alt").resume();
        let error = run.checkpoint(saved.checkpoint_id).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
        assert!(error.message().contains("Workflow graph has changed"));
    }
}
