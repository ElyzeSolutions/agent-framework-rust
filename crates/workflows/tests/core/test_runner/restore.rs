//! What a restore takes, and what it refuses.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_workflows::{
    CheckpointStorage as _, Context, DataValue, Executor, InMemoryCheckpointStorage, Memory,
    RunState, SubWorkflow, Workflow, WorkflowBuilder, WorkflowCheckpoint, WorkflowMessage,
};
use serde_json::{Value, json};

use super::super::test_workflow::{counting_loop, only};
use super::{Number, number, passes, saved};
use crate::helpers::shared;

/// Restores a checkpoint of this workflow after a change.
async fn restore(
    workflow: &Workflow,
    change: impl FnOnce(&mut WorkflowCheckpoint),
) -> Result<agent_framework_workflows::WorkflowResult, Error> {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let mut saved = WorkflowCheckpoint::new(workflow.name(), workflow.signature_hash());
    change(&mut saved);
    let id = storage.save(&saved).await.unwrap();
    workflow.resume().checkpoint(id).storage(storage).await
}

/// The restore fails with this text.
async fn refuses(change: impl FnOnce(&mut WorkflowCheckpoint), text: &str) {
    let workflow = only(&passes("executor_a"));
    let error = restore(&workflow, change).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    assert!(error.message().contains(text), "{error}");
}

fn executor_state(value: Value) -> impl FnOnce(&mut WorkflowCheckpoint) {
    move |saved| {
        saved.state.insert("_executor_state".into(), value);
    }
}

/// Adds its messages up, in its own memory and in the shared state.
fn counter() -> Executor {
    let count = Memory::new(0);
    let memory = count.clone();
    let handler = move |message: Number, ctx: Context<(), Value>| {
        let sum = count.with(|count| {
            *count += message.data;
            *count
        });
        async move {
            let mut history: Vec<i64> = ctx.get_state("history")?.unwrap_or_default();
            history.push(message.data);
            ctx.output(json!({ "sum": sum, "history": history }));
            ctx.set_state("history", history)?;
            Ok(())
        }
    };
    let build = Executor::builder("counter").on(handler);
    build.keep("count", &memory).build().unwrap()
}

#[tokio::test]
async fn test_runner_capture_and_restore_checkpoint_object_roundtrip() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = only(&counter());
    workflow
        .run(number(7))
        .storage(shared(&storage))
        .await
        .unwrap();
    let id = workflow.last_checkpoint_id().unwrap();
    let before = storage.load(&id).await.unwrap();
    assert_eq!(before.graph_signature_hash, workflow.signature_hash());

    // Other numbers, which the restore takes back.
    workflow.run(number(992)).await.unwrap();
    let run = workflow.resume().checkpoint(&id).storage(shared(&storage));
    run.await.unwrap();
    let result = workflow.run(number(1)).await.unwrap();
    let wanted = json!({ "sum": 8, "history": [7, 1] });
    assert_eq!(result.outputs::<Value>(), [wanted]);
    // The saved checkpoint did not change.
    let after = storage.load(&id).await.unwrap();
    assert_eq!(after.state, before.state);
}

#[tokio::test]
async fn test_runner_build_checkpoint_includes_in_flight_messages() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = counting_loop().checkpoints(shared(&storage));
    let workflow = build.build().unwrap();
    workflow.run(number(9)).await.unwrap();
    let all = saved(&storage, workflow.name()).await;
    let waiting = |place: usize| {
        let messages = all[place].messages.iter();
        let messages = messages.map(|(source, all)| (source.as_str(), all.len()));
        messages.collect::<Vec<_>>()
    };
    let input = agent_framework_workflows::internal_source("executor_a");
    assert_eq!(waiting(0), [(input.as_str(), 1)]);
    assert_eq!(waiting(1), [("executor_a", 1)]);
    assert_eq!(waiting(2), []);
}

#[tokio::test]
async fn test_runner_restore_checkpoint_rejects_graph_mismatch() {
    let change = |saved: &mut WorkflowCheckpoint| saved.graph_signature_hash = "hash-b".into();
    refuses(change, "Workflow graph has changed").await;
}

#[tokio::test]
async fn test_runner_restore_from_checkpoint_graph_hash_mismatch() {
    // The checkpoint of another graph, saved by a real run.
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let other = counting_loop().build().unwrap();
    let run = other.run(number(0)).storage(shared(&storage));
    run.await.unwrap();
    let workflow = only(&passes("executor_a"));
    let run = workflow.resume();
    let run = run.checkpoint(other.last_checkpoint_id().unwrap());
    let error = run.storage(storage).await.unwrap_err();
    assert!(error.message().contains("Workflow graph has changed"));
}

#[tokio::test]
async fn test_runner_restore_from_checkpoint_with_external_storage() {
    let reader = Executor::function("reader", |_: Number, ctx: Context<(), String>| async move {
        ctx.output(ctx.get_state("test_key")?.unwrap_or_default());
        Ok(())
    });
    let workflow = only(&reader.unwrap());
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let mut saved = WorkflowCheckpoint::new("test_name", workflow.signature_hash());
    saved.state.insert("test_key".into(), "test_value".into());
    saved.iteration_count = 5;
    let source = agent_framework_workflows::internal_source("reader");
    let message = WorkflowMessage::new(DataValue::new(number(1)), &source);
    saved.messages.insert(source, vec![message]);
    let id = storage.save(&saved).await.unwrap();

    let run = workflow.resume().checkpoint(&id);
    let result = run.storage(shared(&storage)).await.unwrap();
    assert_eq!(result.outputs::<String>(), ["test_value"]);
    let last = storage.load(&workflow.last_checkpoint_id().unwrap()).await;
    let last = last.unwrap();
    assert_eq!(last.iteration_count, 6);
    assert_eq!(last.previous_checkpoint_id, Some(id));
}

#[tokio::test]
async fn test_runner_restore_from_checkpoint_no_storage() {
    let workflow = counting_loop().build().unwrap();
    let error = workflow.resume().checkpoint("nonexistent-id").await;
    let text = "Cannot restore from checkpoint";
    assert!(error.unwrap_err().message().contains(text));
}

#[tokio::test]
async fn test_runner_restore_from_checkpoint_not_found() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let workflow = counting_loop().checkpoints(storage).build().unwrap();
    let error = workflow.resume().checkpoint("nonexistent-id").await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::WorkflowCheckpoint);
    let text = "No checkpoint found with ID nonexistent-id";
    assert!(error.message().contains(text), "{error}");
}

#[tokio::test]
async fn test_runner_restore_executor_states_invalid_states_type() {
    refuses(executor_state(json!("not_a_dict")), "not a dictionary").await;
}

#[tokio::test]
async fn test_runner_restore_executor_states_invalid_state_type() {
    let state = json!({ "executor_a": "not_a_dict" });
    refuses(executor_state(state), "not a dict").await;
}

#[tokio::test]
async fn test_runner_restore_executor_states_missing_executor() {
    let state = json!({ "missing_executor": { "key": "value" } });
    refuses(executor_state(state), "not found during state restoration").await;
}

#[tokio::test]
async fn test_runner_restore_executor_states_no_states() {
    let result = restore(&only(&passes("executor_a")), |_| ()).await;
    assert_eq!(result.unwrap().final_state(), Some(RunState::Idle));
}

/// A handler cannot break the checkpoint with a name that the runner uses.
#[tokio::test]
async fn test_runner_set_executor_state_invalid_existing_states() {
    let bad = Executor::function("executor_a", |_: Number, ctx: Context| async move {
        ctx.set_state("_executor_state", "not_a_dict")?;
        ctx.set_state("_edge_state", "not_a_dict")?;
        Ok(())
    });
    let workflow = only(&bad.unwrap());
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let run = workflow.run(number(0)).storage(shared(&storage));
    run.await.unwrap();
    let id = workflow.last_checkpoint_id().unwrap();
    let run = workflow.resume().checkpoint(id).storage(storage);
    assert_eq!(run.await.unwrap().final_state(), Some(RunState::Idle));
}

#[tokio::test]
async fn test_runner_mark_resumed_sets_previous_checkpoint_id() {
    let workflow = only(&passes("executor_a"));
    assert_eq!(workflow.last_checkpoint_id(), None);
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let mut resumed = WorkflowCheckpoint::new("test_name", workflow.signature_hash());
    resumed.checkpoint_id = "resumed-cp-id".into();
    resumed.iteration_count = 3;
    storage.save(&resumed).await.unwrap();
    let run = workflow.resume().checkpoint("resumed-cp-id");
    run.storage(shared(&storage)).await.unwrap();
    let all = saved(&storage, workflow.name()).await;
    assert_eq!(all[0].iteration_count, 4);
    let previous = all[0].previous_checkpoint_id.as_deref();
    assert_eq!(previous, Some("resumed-cp-id"));
}

#[tokio::test]
async fn test_runner_post_resume_checkpoint_chains_to_resumed_checkpoint() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let build = || counting_loop().name("same").checkpoints(shared(&storage));
    build().build().unwrap().run(number(5)).await.unwrap();
    let old = saved(&storage, "same").await;
    let parent = &old[1].checkpoint_id;
    let workflow = build().build().unwrap();
    let result = workflow.resume().checkpoint(parent).await.unwrap();
    assert_eq!(result.outputs::<i64>(), [10]);

    let known: Vec<&str> = old.iter().map(|one| &*one.checkpoint_id).collect();
    let mut new = saved(&storage, "same").await;
    new.retain(|one| !known.contains(&&*one.checkpoint_id));
    assert!(new.len() > 1);
    let mut previous = parent;
    for one in &new {
        assert_eq!(one.previous_checkpoint_id.as_ref(), Some(previous));
        previous = &one.checkpoint_id;
    }
}

/// The outer workflow takes a checkpoint of the inner one, and the inner one goes on as if nobody looked.
#[tokio::test]
async fn test_runner_build_checkpoint_do_not_advance_previous_checkpoint_id() {
    let storage = Arc::new(InMemoryCheckpointStorage::new());
    let inner = only(&passes("executor_a"));
    let outer = SubWorkflow::new("inner", &inner).build().unwrap();
    let outer = WorkflowBuilder::new(outer).build().unwrap();
    let run = outer.run(number(1)).storage(shared(&storage));
    run.await.unwrap();
    let all = storage.list(outer.name()).await.unwrap();
    assert!(all.len() > 1);
    for saved in all {
        let inner = &saved.state["_executor_state"]["inner"]["sub_workflow_checkpoint"];
        assert_eq!(inner["previous_checkpoint_id"], Value::Null);
        assert!(inner["checkpoint_id"].is_string());
    }
    assert_eq!(inner.last_checkpoint_id(), None);
}
