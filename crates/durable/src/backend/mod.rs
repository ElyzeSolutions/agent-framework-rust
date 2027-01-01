//! The scheduler, as far as this crate uses it.
//!
//! [`Scheduler`] talks to the Durable Task Scheduler or to its emulator. [`MemoryHub`] does the same work inside of this
//! process, for tests and for a first try.

mod fault;
mod memory;
mod scheduler;

pub use memory::MemoryHub;
pub use scheduler::Scheduler;

pub(crate) use fault::{fault, fault_of};

use std::fmt;
use std::time::SystemTime;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use chrono::{DateTime, Utc};
use durabletask::EntityId;
use serde_json::Value;

use crate::time;

/// One message to an entity. Nobody waits for an answer.
#[derive(Clone)]
#[non_exhaustive]
pub struct EntitySignal {
    /// The entity.
    pub entity: EntityId,
    /// What it must do.
    pub operation: String,
    /// The input of the operation.
    pub input: Option<Value>,
    /// Not before this time.
    pub at: Option<SystemTime>,
}

impl EntitySignal {
    /// A signal that goes out now.
    pub fn new(entity: EntityId, operation: impl Into<String>, input: Option<Value>) -> Self {
        Self {
            entity,
            operation: operation.into(),
            input,
            at: None,
        }
    }

    /// Delivers the signal at this time. The scheduler knows the years 1 to 9999, and each other time is an error when the signal goes out.
    #[must_use]
    pub fn at(mut self, time: SystemTime) -> Self {
        self.at = Some(time);
        self
    }

    /// The time for the scheduler.
    fn due(&self) -> Result<Option<DateTime<Utc>>> {
        let due = |at| {
            let text = "A signal needs a time between the years 1 and 9999.";
            time::of_clock(at).ok_or_else(|| Error::new(ErrorKind::InvalidValue, text))
        };
        self.at.map(due).transpose()
    }
}

/// The input is private: it has the text of the conversation.
impl fmt::Debug for EntitySignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntitySignal")
            .field("entity", &self.entity)
            .field("operation", &self.operation)
            .field("at", &self.at)
            .finish_non_exhaustive()
    }
}

/// The start of an orchestration.
#[derive(Clone)]
#[non_exhaustive]
pub struct RunStart {
    /// The id of the instance. A second start with the same id is an error.
    pub id: String,
    /// The name of the orchestration.
    pub name: String,
    /// The version of its code. Empty: the code without a version.
    pub version: String,
    /// The input.
    pub input: Option<Value>,
}

impl RunStart {
    /// A start of the code without a version.
    pub fn new(id: impl Into<String>, name: impl Into<String>, input: Option<Value>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: String::new(),
            input,
        }
    }
}

/// The input is private.
impl fmt::Debug for RunStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunStart")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

/// How far an orchestration is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RunPhase {
    /// It waits for its first step.
    Pending,
    /// It works, or it waits for a step.
    Running,
    /// Somebody paused it.
    Suspended,
    /// It ended with a result.
    Completed,
    /// It ended with an error.
    Failed,
    /// Somebody ended it.
    Terminated,
    /// It was cancelled.
    Cancelled,
}

impl RunPhase {
    /// True when nothing changes any more.
    #[must_use]
    pub const fn is_final(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Failed | Self::Terminated | Self::Cancelled
        )
    }
}

/// Why an orchestration failed.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunFailure {
    /// The kind of the error.
    pub kind: String,
    /// The text of the error. It can have private text of the program.
    pub message: String,
}

impl RunFailure {
    /// A failure of this kind.
    #[must_use]
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
}

impl fmt::Debug for RunFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunFailure")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// What the scheduler knows about an orchestration.
#[derive(Clone)]
#[non_exhaustive]
pub struct OrchestrationInfo {
    /// The id of the instance.
    pub id: String,
    /// The name of the orchestration.
    pub name: String,
    /// The version of its code.
    pub version: String,
    /// How far it is.
    pub phase: RunPhase,
    /// What the code says about itself.
    pub status: Option<Value>,
    /// The result.
    pub output: Option<Value>,
    /// The error.
    pub failure: Option<RunFailure>,
    /// The instance that started this one.
    pub parent: Option<String>,
    /// The time of the start.
    pub created: Option<SystemTime>,
    /// The time of the last step.
    pub updated: Option<SystemTime>,
}

/// Status and result are private.
impl OrchestrationInfo {
    /// The state of an orchestration. All that it does not say is empty.
    pub fn new(id: impl Into<String>, name: impl Into<String>, phase: RunPhase) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            version: String::new(),
            phase,
            status: None,
            output: None,
            failure: None,
            parent: None,
            created: None,
            updated: None,
        }
    }
}

impl fmt::Debug for OrchestrationInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OrchestrationInfo")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("version", &self.version)
            .field("phase", &self.phase)
            .field("failure", &self.failure)
            .finish_non_exhaustive()
    }
}

/// The scheduler for a client.
///
/// Each error has one of these kinds: `Unsupported`, `InvalidValue` for a request that the scheduler refuses, `TimedOut`, `Cancelled`,
/// `Integration` for all others. The text has a code and no content.
pub trait Backend: Send + Sync {
    /// Sends a signal. `Ok` says that the scheduler has it, not that it ran.
    fn signal(&self, signal: EntitySignal) -> BoxFuture<'_, Result<()>>;

    /// Reads the saved state of an entity as JSON text. `None`: there is no state.
    fn entity<'a>(&'a self, entity: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>>;

    /// Starts an orchestration. An id that is in use gives an error.
    fn start(&self, start: RunStart) -> BoxFuture<'_, Result<()>>;

    /// Reads the state of an orchestration.
    fn run<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>>;

    /// Sends an event to an orchestration.
    fn raise<'a>(
        &'a self,
        id: &'a str,
        event: &'a str,
        input: Option<Value>,
    ) -> BoxFuture<'a, Result<()>>;

    /// Ends an orchestration and all that it started. Steps that run now are not interrupted.
    fn terminate<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>>;

    /// Removes an orchestration that ended, with its history. `false`: there is none.
    fn purge<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool>>;
}

#[deny(clippy::missing_trait_methods)]
impl<B: Backend + ?Sized> Backend for std::sync::Arc<B> {
    fn signal(&self, signal: EntitySignal) -> BoxFuture<'_, Result<()>> {
        (**self).signal(signal)
    }

    fn entity<'a>(&'a self, entity: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        (**self).entity(entity)
    }

    fn start(&self, start: RunStart) -> BoxFuture<'_, Result<()>> {
        (**self).start(start)
    }

    fn run<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        (**self).run(id)
    }

    fn raise<'a>(
        &'a self,
        id: &'a str,
        event: &'a str,
        input: Option<Value>,
    ) -> BoxFuture<'a, Result<()>> {
        (**self).raise(id, event, input)
    }

    fn terminate<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        (**self).terminate(id)
    }

    fn purge<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<bool>> {
        (**self).purge(id)
    }
}
