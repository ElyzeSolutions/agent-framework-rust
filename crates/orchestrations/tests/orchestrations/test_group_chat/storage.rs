//! Checkpoints of a group chat.

use std::sync::Arc;

use agent_framework_workflows::{CheckpointStorage, InMemoryCheckpointStorage};

use super::{alone, two};
use crate::common::{outputs, streamed};
use crate::helpers::{TempFolder, checkpoints};

mod test_checkpointing {
    use super::*;

    #[tokio::test]
    async fn test_workflow_with_checkpointing() {
        let storage: Arc<dyn CheckpointStorage> = Arc::new(InMemoryCheckpointStorage::new());
        let workflow = alone().max_rounds(1).checkpoints(storage).build().unwrap();
        assert_eq!(workflow.name(), "GroupChat");
        let events = streamed(workflow.run("test task".to_owned())).await;
        assert_eq!(outputs(&events).len(), 1);
    }
}

#[tokio::test]
async fn test_group_chat_checkpoint_runtime_only() {
    let storage: Arc<dyn CheckpointStorage> = Arc::new(InMemoryCheckpointStorage::new());
    let run = two()
        .build()
        .unwrap()
        .run("runtime checkpoint test".to_owned());
    let events = streamed(run.storage(Arc::clone(&storage))).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_ne!(checkpoints(&*storage, "GroupChat").await.len(), 0);
}

#[tokio::test]
async fn test_group_chat_checkpoint_runtime_overrides_buildtime() {
    let folders = (TempFolder::new(), TempFolder::new());
    let (of_build, of_run) = (folders.0.storage(), folders.1.storage());
    let workflow = two().checkpoints(Arc::clone(&of_build)).build().unwrap();
    let run = workflow.run("override test".to_owned());
    let events = streamed(run.storage(Arc::clone(&of_run))).await;
    assert_eq!(outputs(&events).len(), 1);
    assert_ne!(checkpoints(&*of_run, "GroupChat").await.len(), 0);
    assert_eq!(checkpoints(&*of_build, "GroupChat").await.len(), 0);
}
