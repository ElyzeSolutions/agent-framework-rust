//! `test_sequential.py`: goes on from a checkpoint.

use std::sync::Arc;

use agent_framework_orchestrations::SequentialBuilder;
use agent_framework_workflows::{CheckpointStorage, InMemoryCheckpointStorage};

use super::two;
use crate::common::{outputs, pairs, streamed};
use crate::helpers::{TempFolder, checkpoints};

fn memory() -> Arc<dyn CheckpointStorage> {
    Arc::new(InMemoryCheckpointStorage::new())
}

#[tokio::test]
async fn test_sequential_checkpoint_resume_round_trip() {
    let storage = memory();
    let builder = || -> SequentialBuilder { two().checkpoints(Arc::clone(&storage)) };
    let workflow = builder().build().unwrap();
    assert_eq!(workflow.name(), "Sequential");
    let events = streamed(workflow.run("checkpoint sequential".to_owned())).await;
    assert_eq!(outputs(&events), pairs(&[("A2", "A2 reply")]));

    let saved = checkpoints(&*storage, "Sequential").await;
    let again = builder().build().unwrap();
    let resumed = streamed(again.resume().checkpoint(saved[0].as_str())).await;
    assert_eq!(outputs(&resumed), outputs(&events));
}

#[tokio::test]
async fn test_sequential_checkpoint_runtime_only() {
    let storage = memory();
    let run = two().build().unwrap().run("runtime checkpoint".to_owned());
    let events = streamed(run.storage(Arc::clone(&storage))).await;

    let saved = checkpoints(&*storage, "Sequential").await;
    let run = two().build().unwrap().resume();
    let run = run.checkpoint(saved[0].as_str()).storage(storage);
    assert_eq!(outputs(&streamed(run).await), outputs(&events));
}

#[tokio::test]
async fn test_sequential_checkpoint_runtime_overrides_buildtime() {
    let folders = (TempFolder::new(), TempFolder::new());
    let (of_build, of_run) = (folders.0.storage(), folders.1.storage());
    let workflow = two().checkpoints(Arc::clone(&of_build)).build().unwrap();
    let run = workflow.run("override test".to_owned());
    let events = streamed(run.storage(Arc::clone(&of_run))).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_ne!(checkpoints(&*of_run, "Sequential").await.len(), 0);
    assert_eq!(checkpoints(&*of_build, "Sequential").await.len(), 0);
}
