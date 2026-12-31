//! Checkpoints of a run.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_workflows::{
    CheckpointStorage, Context, DataValue, Executor, InMemoryCheckpointStorage, RequestInfo,
    RunState, Workflow, WorkflowBuilder, WorkflowCheckpoint, WorkflowData as _,
};
use futures_util::StreamExt as _;

use super::{approver, increment, number, only, simple_loop};
use crate::helpers::{TempFolder, named, read, shared, states};

/// The run can only fail because it has no storage.
fn has_no_storage(error: &Error) {
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    let text = error.message();
    assert!(text.contains("Cannot restore from checkpoint"), "{text}");
    assert!(text.contains("either provide a storage"), "{text}");
}

#[tokio::test]
async fn test_workflow_with_checkpointing_enabled() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let workflow = simple_loop().checkpoints(shared(&storage)).build().unwrap();
    workflow.run("test message".to_owned()).await.unwrap();
    // One for the input, and one for the round.
    assert_eq!(storage.list(workflow.name()).await.unwrap().len(), 2);
}

#[tokio::test]
async fn test_workflow_checkpointing_not_enabled_for_external_restore() {
    let workflow = simple_loop().build().unwrap();
    let run = workflow.resume().checkpoint("fake-checkpoint-id");
    has_no_storage(&run.await.unwrap_err());
}

#[tokio::test]
async fn test_workflow_run_stream_from_checkpoint_no_checkpointing_enabled() {
    let workflow = simple_loop().build().unwrap();
    let run = workflow.resume().checkpoint("fake_checkpoint_id");
    let (_, error) = read(run.stream()).await;
    has_no_storage(&error.unwrap());
}

#[tokio::test]
async fn test_workflow_run_stream_from_checkpoint_invalid_checkpoint() {
    let folder = TempFolder::new();
    let workflow = simple_loop().checkpoints(folder.storage()).build().unwrap();
    let run = workflow.resume().checkpoint("nonexistent_checkpoint_id");
    let error = read(run.stream()).await.1.unwrap();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    let text = "No checkpoint found with ID nonexistent_checkpoint_id";
    assert!(error.message().contains(text), "{error}");
}

#[tokio::test]
async fn test_workflow_run_stream_from_checkpoint_with_external_storage() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let workflow = simple_loop().build().unwrap();
    let run = |id: String| {
        let run = workflow.resume().checkpoint(id).storage(shared(&storage));
        read(run.stream())
    };
    let other = WorkflowCheckpoint::new("test-workflow", "test-graph-signature");
    let id = storage.save(&other).await.unwrap();
    // The run finds the checkpoint, but it belongs to another graph.
    let error = run(id).await.1.unwrap();
    assert!(error.message().contains("Workflow graph has changed"));

    let fits = WorkflowCheckpoint::new("test-workflow", workflow.signature_hash());
    let id = storage.save(&fits).await.unwrap();
    assert!(run(id).await.1.is_none());
}

#[tokio::test]
async fn test_workflow_run_from_checkpoint_non_streaming() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let workflow = simple_loop().checkpoints(shared(&storage)).build().unwrap();
    let saved = WorkflowCheckpoint::new(workflow.name(), workflow.signature_hash());
    let id = storage.save(&saved).await.unwrap();
    let result = workflow.resume().checkpoint(id).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    assert_eq!(result.output_values().len(), 0);
}

#[tokio::test]
async fn test_workflow_run_stream_from_checkpoint_with_responses() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let workflow = simple_loop().checkpoints(shared(&storage)).build().unwrap();
    let mut saved = WorkflowCheckpoint::new(workflow.name(), workflow.signature_hash());
    let request = RequestInfo {
        request_id: "request_123".into(),
        source_executor_id: "test_executor".into(),
        data: DataValue::new("Mock".to_owned()),
        response_type: String::data_type(),
    };
    saved
        .pending_request_info_events
        .insert("request_123".into(), request);
    let id = storage.save(&saved).await.unwrap();
    let (events, error) = read(workflow.resume().checkpoint(id).stream()).await;
    assert!(error.is_none());
    assert_eq!(named(&events, "request_info").len(), 1);
    let last = states(&events).last().copied();
    assert_eq!(last, Some(RunState::IdleWithPendingRequests));
}

#[tokio::test]
async fn test_cancel_pending_requests_restores_checkpoint_before_cancellation() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || {
        WorkflowBuilder::new(approver("approver"))
            .name("cold-core-cancellation")
            .checkpoints(shared(&storage))
            .build()
            .unwrap()
    };
    let paused = build().run(number(7)).await.unwrap();
    let id = paused.requests()[0].request_id.clone();
    let checkpoint = storage.latest("cold-core-cancellation").await.unwrap();
    let checkpoint = checkpoint.unwrap();
    assert!(checkpoint.pending_request_info_events.contains_key(&id));

    let run = build().resume().checkpoint(checkpoint.checkpoint_id);
    let cancelled = run.cancel([id]).await.unwrap();
    assert_eq!(cancelled.requests().len(), 0);
    assert_eq!(cancelled.final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_workflow_checkpoint_runtime_only_configuration() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let workflow = simple_loop().build().unwrap();
    let run = workflow.run("runtime checkpoint test".to_owned());
    let result = run.storage(shared(&storage)).await.unwrap();
    assert_eq!(result.final_state(), Some(RunState::Idle));
    for saved in storage.list(workflow.name()).await.unwrap() {
        let run = simple_loop().build().unwrap().resume();
        let run = run
            .checkpoint(saved.checkpoint_id)
            .storage(shared(&storage));
        assert_eq!(run.await.unwrap().final_state(), Some(RunState::Idle));
    }
}

#[tokio::test]
async fn test_workflow_checkpoint_runtime_overrides_buildtime() {
    let (one, two) = (TempFolder::new(), TempFolder::new());
    let (built, runtime) = (one.storage(), two.storage());
    let workflow = simple_loop().checkpoints(shared(&built)).build().unwrap();
    let run = workflow.run("override test".to_owned());
    run.storage(shared(&runtime)).await.unwrap();
    assert_eq!(runtime.list(workflow.name()).await.unwrap().len(), 2);
    assert_eq!(built.list(workflow.name()).await.unwrap().len(), 0);
}

#[tokio::test]
async fn test_workflow_stale_runtime_checkpoint_storage_not_inherited() {
    let folder = TempFolder::new();
    let storage = folder.storage();
    let workflow = only(&increment("stale_storage_exec", 3, 1));
    let run = workflow.run(number(0)).storage(shared(&storage));
    run.await.unwrap();
    let before = storage.list(workflow.name()).await.unwrap().len();
    assert!(before > 0);
    // The next run did not ask for a storage.
    workflow.run(number(0)).await.unwrap();
    let after = storage.list(workflow.name()).await.unwrap().len();
    assert_eq!(after, before);
}

#[tokio::test]
async fn test_workflow_partial_stream_does_not_clobber_successor_runtime_storage() {
    let (one, two) = (TempFolder::new(), TempFolder::new());
    let workflow = only(&increment("storage_finalizer_exec", 100, 1));
    let mut first = workflow.run(number(0)).storage(one.storage()).stream();
    first.next().await.unwrap().unwrap();
    drop(first);
    let before = one.storage().list(workflow.name()).await.unwrap().len();
    let second = workflow.run(number(0)).storage(two.storage());
    second.await.unwrap();
    // One for the input, and one for each of the two rounds.
    assert_eq!(two.storage().list(workflow.name()).await.unwrap().len(), 3);
    let after = one.storage().list(workflow.name()).await.unwrap().len();
    assert_eq!(after, before);
}

/// A workflow that waits at the request `approval-1`.
async fn paused(storage: Option<Arc<InMemoryCheckpointStorage>>) -> Workflow {
    let build = Executor::builder("approval_executor").on(|_: String, ctx: Context| async move {
        ctx.ask_with_id::<_, String>("approval-1", "submit_refund".to_owned());
        Ok(())
    });
    let build = build.on_answer(
        |_: String, _: String, ctx: Context<(), String>| async move {
            ctx.output("done".to_owned());
            Ok(())
        },
    );
    let mut workflow = WorkflowBuilder::new(build.build().unwrap());
    if let Some(storage) = storage {
        workflow = workflow.checkpoints(storage);
    }
    let workflow = workflow.build().unwrap();
    workflow.run("go".to_owned()).await.unwrap();
    workflow
}

#[tokio::test]
async fn test_resolve_pause_checkpoint_id_prefers_runner_over_shared_latest() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = paused(Some(Arc::clone(&storage))).await;
    let pause = workflow.last_checkpoint_id();
    assert!(pause.is_some());
    let mut competing = WorkflowCheckpoint::new(workflow.name(), "competing");
    competing.timestamp = "9999-01-01T00:00:00+00:00".into();
    storage.save(&competing).await.unwrap();
    assert_eq!(workflow.new_checkpoint_id(), pause);
}

#[tokio::test]
async fn test_resolve_pause_checkpoint_id_requires_run_scoped_change_without_storage() {
    let workflow = paused(None).await;
    assert_eq!(workflow.new_checkpoint_id(), None);
    // A checkpoint of an earlier run does not belong to a run that saves none.
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let answer = || workflow.resume().answer("approval-1", "yes".to_owned());
    answer().await.unwrap();
    let run = workflow.run("go".to_owned()).storage(storage);
    run.await.unwrap();
    assert!(workflow.new_checkpoint_id().is_some());
    answer().await.unwrap();
    workflow.run("go".to_owned()).await.unwrap();
    assert!(workflow.last_checkpoint_id().is_some());
    assert_eq!(workflow.new_checkpoint_id(), None);
}

#[tokio::test]
async fn test_resolve_pause_checkpoint_id_excludes_restored_checkpoint() {
    // The checkpoint holds the input. The round after it fails, so the run saves nothing.
    let fails = Executor::function("fails", |_: String, _: Context| async {
        Err("broken".into())
    });
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = WorkflowBuilder::new(fails.unwrap()).checkpoints(storage);
    let workflow = build.build().unwrap();
    workflow.run("go".to_owned()).await.unwrap_err();
    let restored = workflow.last_checkpoint_id().unwrap();
    assert_eq!(workflow.new_checkpoint_id(), Some(restored.clone()));
    let run = workflow.resume().checkpoint(&restored);
    run.await.unwrap_err();
    assert_eq!(workflow.last_checkpoint_id(), Some(restored));
    assert_eq!(workflow.new_checkpoint_id(), None);
}

#[tokio::test]
async fn test_resolve_pause_checkpoint_id_uses_builder_storage() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = paused(Some(Arc::clone(&storage))).await;
    let id = workflow.new_checkpoint_id().unwrap();
    let saved = storage.load(&id).await.unwrap();
    assert!(saved.pending_request_info_events.contains_key("approval-1"));
}
