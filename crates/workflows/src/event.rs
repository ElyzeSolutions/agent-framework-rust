//! What a run tells its reader.

use std::sync::Arc;

use agent_framework_core::types::{Error, JsonMap};
use serde::{Deserialize, Serialize};

use crate::{DataValue, RequestInfo, WorkflowData};

/// The state of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[non_exhaustive]
pub enum RunState {
    /// The run began.
    Started,
    /// Executors work.
    InProgress,
    /// Executors work, and a request waits for its answer.
    InProgressPendingRequests,
    /// Nothing is left to do.
    Idle,
    /// Nothing is left to do before a request has its answer.
    IdleWithPendingRequests,
    /// The run ended with an error.
    Failed,
    /// Somebody stopped the run.
    Cancelled,
}

/// Who made an event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
#[non_exhaustive]
pub enum EventOrigin {
    /// The workflow itself.
    Framework,
    /// The code of an executor.
    Executor,
}

/// A failure as data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ErrorDetails {
    /// The kind of the error.
    pub error_type: String,
    /// The text of the error, or only its kind when sensitive data is off.
    pub message: String,
    /// The causes, one on each line. Only with sensitive data.
    pub traceback: Option<String>,
    /// The executor that failed.
    pub executor_id: Option<String>,
    /// More facts.
    pub extra: Option<JsonMap>,
}

impl ErrorDetails {
    /// The details of an error that is no [`Error`] of this process.
    #[must_use]
    pub fn named(error_type: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            error_type: error_type.into(),
            message: message.into(),
            traceback: None,
            executor_id: None,
            extra: None,
        }
    }

    /// Describes an error. Without `sensitive` the text of the error stays out, because it can hold data of a person.
    #[must_use]
    pub fn new(error: &Error, sensitive: bool) -> Self {
        let error_type = format!("{:?}", error.kind());
        let traceback = sensitive.then(|| {
            let mut lines = vec![error.to_string()];
            let mut next = std::error::Error::source(error);
            while let Some(cause) = next {
                lines.push(cause.to_string());
                next = cause.source();
            }
            lines.join("\ncaused by: ")
        });
        Self {
            message: if sensitive {
                error.to_string()
            } else {
                error_type.clone()
            },
            error_type,
            traceback,
            executor_id: None,
            extra: None,
        }
    }

    pub(crate) fn of(mut self, executor_id: &str) -> Self {
        self.executor_id = Some(executor_id.to_owned());
        self
    }
}

/// An event of a run, in the order in which things happen.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum WorkflowEvent {
    /// The run began.
    Started,
    /// The run has a new state.
    Status {
        /// The new state.
        state: RunState,
    },
    /// The run failed. The error comes after this event.
    Failed {
        /// What went wrong.
        details: ErrorDetails,
    },
    /// An output of the workflow.
    Output {
        /// The executor that yields it.
        executor_id: Arc<str>,
        /// The output.
        data: DataValue,
    },
    /// An output of an executor in the middle of the workflow, for a reader that shows progress.
    Intermediate {
        /// The executor that yields it.
        executor_id: Arc<str>,
        /// The output.
        data: DataValue,
    },
    /// Something is wrong, and the run goes on.
    Warning {
        /// The text for a person.
        message: String,
        /// Who warns.
        origin: EventOrigin,
    },
    /// A round begins.
    SuperstepStarted {
        /// The number of the round. The first one is 1.
        iteration: usize,
    },
    /// A round ended.
    SuperstepCompleted {
        /// The number of the round.
        iteration: usize,
    },
    /// An executor gets a message.
    ExecutorInvoked {
        /// The executor.
        executor_id: Arc<str>,
        /// The message.
        data: DataValue,
    },
    /// An executor finished a message.
    ExecutorCompleted {
        /// The executor.
        executor_id: Arc<str>,
        /// All messages that it sent, then all outputs that it yielded.
        data: Vec<DataValue>,
    },
    /// An executor failed.
    ExecutorFailed {
        /// The executor.
        executor_id: Arc<str>,
        /// What went wrong.
        details: ErrorDetails,
    },
    /// A step did not run, because its result is known from before.
    ExecutorBypassed {
        /// The step.
        executor_id: Arc<str>,
        /// The known result.
        data: DataValue,
    },
    /// An executor ended the run, see [`Context::halt`](crate::Context::halt).
    Halted {
        /// The executor.
        executor_id: Arc<str>,
    },
    /// An event of an executor with a name of its own.
    Custom {
        /// The name, for example `group_chat`.
        name: String,
        /// The executor.
        executor_id: Arc<str>,
        /// The content.
        data: DataValue,
    },
    /// An executor asks the outside.
    #[serde(untagged)]
    Request(RequestInfo),
}

/// What a name is reserved for, when an executor may not use it for an own event.
pub(crate) fn reserved(name: &str) -> Option<&'static str> {
    match name {
        "started" | "status" | "failed" => Some("framework lifecycle notifications"),
        "halted" => Some("`Context::halt`"),
        "output" | "intermediate" => Some("`Context::output`"),
        _ => None,
    }
}

impl WorkflowEvent {
    /// The name of the kind of event, for example `executor_invoked`. An own event gives its own name.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Started => "started",
            Self::Status { .. } => "status",
            Self::Failed { .. } => "failed",
            Self::Output { .. } => "output",
            Self::Intermediate { .. } => "intermediate",
            Self::Request(_) => "request_info",
            Self::Warning { .. } => "warning",
            Self::SuperstepStarted { .. } => "superstep_started",
            Self::SuperstepCompleted { .. } => "superstep_completed",
            Self::ExecutorInvoked { .. } => "executor_invoked",
            Self::ExecutorCompleted { .. } => "executor_completed",
            Self::ExecutorFailed { .. } => "executor_failed",
            Self::ExecutorBypassed { .. } => "executor_bypassed",
            Self::Halted { .. } => "halted",
            Self::Custom { name, .. } => name,
        }
    }

    /// Who made the event.
    #[must_use]
    pub fn origin(&self) -> EventOrigin {
        match self {
            Self::Request(_) | Self::Halted { .. } | Self::Custom { .. } => EventOrigin::Executor,
            Self::Warning { origin, .. } => *origin,
            _ => EventOrigin::Framework,
        }
    }

    /// The executor that the event is about.
    #[must_use]
    pub fn executor_id(&self) -> Option<&str> {
        match self {
            Self::Output { executor_id, .. }
            | Self::Intermediate { executor_id, .. }
            | Self::ExecutorInvoked { executor_id, .. }
            | Self::ExecutorCompleted { executor_id, .. }
            | Self::ExecutorFailed { executor_id, .. }
            | Self::ExecutorBypassed { executor_id, .. }
            | Self::Halted { executor_id }
            | Self::Custom { executor_id, .. } => Some(executor_id),
            Self::Request(request) => Some(&request.source_executor_id),
            _ => None,
        }
    }

    /// The one value of the event, if it has one.
    #[must_use]
    pub fn data(&self) -> Option<&DataValue> {
        match self {
            Self::Output { data, .. }
            | Self::Intermediate { data, .. }
            | Self::ExecutorInvoked { data, .. }
            | Self::ExecutorBypassed { data, .. }
            | Self::Custom { data, .. } => Some(data),
            Self::Request(request) => Some(&request.data),
            _ => None,
        }
    }

    /// The output of the workflow as this type, if the event is one.
    #[must_use]
    pub fn output<T: WorkflowData>(&self) -> Option<T> {
        match self {
            Self::Output { data, .. } => data.get(),
            _ => None,
        }
    }
}
