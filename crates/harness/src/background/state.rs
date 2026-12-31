//! What a session keeps about the tasks. The form is the one of the Python version.

use std::fmt;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use super::execution::Outcome;

/// How far a task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum BackgroundTaskStatus {
    /// The agent works.
    Running,
    /// There is an answer.
    Completed,
    /// The agent failed, or somebody stopped it.
    Failed,
    /// The task ran in another process, or nobody has it any more. Its answer does not come.
    Lost,
}

impl BackgroundTaskStatus {
    /// The name that the model reads.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Lost => "lost",
        }
    }
}

impl fmt::Display for BackgroundTaskStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One task, as the session keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct BackgroundTaskInfo {
    /// The number of the task in its session.
    pub id: i64,
    /// The agent, with the name that the model wrote.
    pub agent_name: String,
    /// What the model wrote to know the task again.
    pub description: String,
    /// How far it is.
    pub status: BackgroundTaskStatus,
    /// The answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_text: Option<String>,
    /// Why there is no answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_text: Option<String>,
    /// Which run of the agent this is about. Each start and each continuation has its own id, so an old copy of a session never gets the
    /// answer of a newer run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_id: Option<String>,
    /// Fields that another version wrote.
    #[serde(flatten)]
    pub other: JsonMap,
}

impl BackgroundTaskInfo {
    /// A task that runs.
    #[must_use]
    pub fn new(id: i64, agent_name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            id,
            agent_name: agent_name.into(),
            description: description.into(),
            status: BackgroundTaskStatus::Running,
            result_text: None,
            error_text: None,
            execution_id: None,
            other: JsonMap::new(),
        }
    }

    /// A new run of the agent began.
    pub(super) fn begin(&mut self, execution_id: &str) {
        self.status = BackgroundTaskStatus::Running;
        self.result_text = None;
        self.error_text = None;
        self.execution_id = Some(execution_id.to_owned());
    }

    /// The run ended.
    pub(super) fn end(&mut self, outcome: &Outcome) {
        self.status = outcome.status();
        (self.result_text, self.error_text) = match outcome {
            Outcome::Completed(text) => (Some(text.clone()), None),
            Outcome::Failed(text) => (None, Some(text.clone())),
            Outcome::Canceled => (None, Some("Task was canceled.".to_owned())),
        };
    }

    /// The line for the model.
    pub(super) fn line(&self) -> String {
        format!(
            "- Task {} [{}] ({}): {}",
            self.id, self.status, self.agent_name, self.description
        )
    }
}

/// All tasks of a session for one provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct TaskState {
    #[serde(default = "first_id")]
    pub(super) next_task_id: i64,
    #[serde(default)]
    pub(super) tasks: Vec<BackgroundTaskInfo>,
    #[serde(flatten)]
    other: JsonMap,
}

fn first_id() -> i64 {
    1
}

impl Default for TaskState {
    fn default() -> Self {
        Self {
            next_task_id: first_id(),
            tasks: Vec::new(),
            other: JsonMap::new(),
        }
    }
}

impl TaskState {
    pub(super) fn find_mut(&mut self, id: i64) -> Option<&mut BackgroundTaskInfo> {
        self.tasks.iter_mut().find(|task| task.id == id)
    }
}
