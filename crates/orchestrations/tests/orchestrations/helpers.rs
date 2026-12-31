//! What many of these tests use.

use std::sync::Arc;

use agent_framework_core::types::Message;
use agent_framework_workflows::{
    AgentExecutorResponse, CheckpointStorage, Executor, FileCheckpointStorage, RequestInfo,
    RunState, WorkflowEvent,
};

/// Who shows progress.
pub fn progress(events: &[WorkflowEvent]) -> Vec<&str> {
    let events = events.iter();
    let ids = events.filter_map(|event| match event {
        WorkflowEvent::Intermediate { executor_id, .. } => Some(&**executor_id),
        _ => None,
    });
    ids.collect()
}

/// True when the run has nothing left to do and no open request.
pub fn is_idle(events: &[WorkflowEvent]) -> bool {
    let is_idle = |event: &WorkflowEvent| {
        matches!(
            event,
            WorkflowEvent::Status {
                state: RunState::Idle
            }
        )
    };
    events.iter().any(is_idle)
}

/// The questions about answers of agents.
pub fn questions(events: &[WorkflowEvent]) -> Vec<&RequestInfo> {
    let requests = events.iter().filter_map(|event| match event {
        WorkflowEvent::Request(request) if request.data.is::<AgentExecutorResponse>() => {
            Some(request)
        }
        _ => None,
    });
    requests.collect()
}

/// The roles and texts of messages.
pub fn lines(messages: &[Message]) -> Vec<(String, String)> {
    let messages = messages.iter();
    messages
        .map(|message| (message.role.to_string(), message.text()))
        .collect()
}

/// The ids of executors, in the order of the alphabet.
pub fn ids(executors: Vec<&Executor>) -> Vec<&str> {
    let mut ids: Vec<&str> = executors.into_iter().map(Executor::id).collect();
    ids.sort_unstable();
    ids
}

/// The ids of all checkpoints, the oldest first.
pub async fn checkpoints(storage: &dyn CheckpointStorage, workflow: &str) -> Vec<String> {
    let mut all = storage.list(workflow).await.unwrap();
    all.sort_by(|one, two| one.timestamp.cmp(&two.timestamp));
    all.into_iter().map(|one| one.checkpoint_id).collect()
}

/// An empty folder that disappears at the end of the test.
pub struct TempFolder(std::path::PathBuf);

impl TempFolder {
    pub fn new() -> Self {
        let name = format!("orchestrations-{}", uuid::Uuid::new_v4());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A storage in this folder.
    pub fn storage(&self) -> Arc<dyn CheckpointStorage> {
        Arc::new(FileCheckpointStorage::new(&self.0).unwrap())
    }

    /// The names of all JSON files, without the end of the name.
    pub fn files(&self) -> Vec<String> {
        let files = std::fs::read_dir(&self.0).unwrap();
        let files = files.map(|file| file.unwrap().path());
        let files = files.filter(|path| path.extension().is_some_and(|end| end == "json"));
        let mut names: Vec<String> = files
            .map(|path| path.file_stem().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
