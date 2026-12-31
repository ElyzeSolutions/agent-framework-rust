//! Python: `core/tests/workflow/test_checkpoint_validation.py`.

use std::sync::Arc;

use agent_framework_core::types::ErrorKind;
use agent_framework_workflows::{
    CheckpointStorage as _, Context, Executor, InMemoryCheckpointStorage, RunState, Workflow,
    WorkflowBuilder,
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
