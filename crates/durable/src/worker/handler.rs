//! What code of a worker gets and gives back.

use std::fmt;

use agent_framework_core::types::Error;
use agent_framework_core::{BoxFuture, StopToken};
use durabletask::EntityId;
use serde_json::Value;

use crate::backend::EntitySignal;

/// Why a step has no result.
#[derive(Debug)]
pub enum Fault {
    /// The step failed. Nothing of it is saved, and nobody tries it again. The caller sees the text of the error.
    Failed(Error),
    /// The step is not finished, and another worker must do it. The scheduler gives it out again.
    Redeliver,
}

impl From<Error> for Fault {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

/// One operation of an entity. The scheduler can give out the same operation twice.
#[derive(Clone)]
#[non_exhaustive]
pub struct EntityCall {
    /// The entity.
    pub entity: EntityId,
    /// The operation.
    pub operation: String,
    /// The input as JSON.
    pub input: Option<Value>,
    /// The saved state as JSON text.
    pub state: Option<String>,
    /// `state` is the one that the scheduler has. `false`: an earlier operation of the same delivery changed it, and nobody saved that yet.
    /// The delivery can still get lost, so the code must not remove what it would need for a second try.
    pub is_saved: bool,
    /// Nobody waits for an answer.
    pub is_signal: bool,
    /// Stops when the worker ends and the time for its running steps is over. The code then gives back [`Fault::Redeliver`].
    pub ending: StopToken,
}

impl EntityCall {
    /// A call of an entity without a state.
    pub fn new(entity: EntityId, operation: impl Into<String>, input: Option<Value>) -> Self {
        Self {
            entity,
            operation: operation.into(),
            input,
            state: None,
            is_saved: true,
            is_signal: false,
            ending: StopToken::new(),
        }
    }
}

/// Input and state are private.
impl fmt::Debug for EntityCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EntityCall")
            .field("entity", &self.entity)
            .field("operation", &self.operation)
            .field("is_signal", &self.is_signal)
            .finish_non_exhaustive()
    }
}

/// What becomes of the state of an entity.
#[derive(Clone, Default, PartialEq, Eq)]
pub enum StateWrite {
    /// It stays as it is.
    #[default]
    Keep,
    /// This JSON text takes its place.
    Replace(String),
    /// The entity has no state any more.
    Delete,
}

/// The state is private.
impl fmt::Debug for StateWrite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Keep => f.write_str("Keep"),
            Self::Replace(state) => write!(f, "Replace({} bytes)", state.len()),
            Self::Delete => f.write_str("Delete"),
        }
    }
}

/// The result of an operation. All parts are saved together, or none of them.
#[derive(Debug, Clone, Default)]
pub struct EntityReply {
    /// The state.
    pub state: StateWrite,
    /// The answer for a caller that waits.
    pub result: Option<Value>,
    /// Signals to entities, also to this one.
    pub signals: Vec<EntitySignal>,
}

/// The code of an entity. One entity does one operation at a time.
pub trait EntityHandler: Send + Sync {
    /// Does one operation.
    fn call(&self, call: EntityCall) -> BoxFuture<'_, Result<EntityReply, Fault>>;
}

impl<F> EntityHandler for F
where
    F: Fn(EntityCall) -> BoxFuture<'static, Result<EntityReply, Fault>> + Send + Sync,
{
    fn call(&self, call: EntityCall) -> BoxFuture<'_, Result<EntityReply, Fault>> {
        self(call)
    }
}

/// One step of an orchestration. The scheduler can give out the same step twice.
#[derive(Clone)]
#[non_exhaustive]
pub struct ActivityCall {
    /// The orchestration that waits.
    pub instance: String,
    /// The name of the step.
    pub name: String,
    /// The number of the step in its orchestration.
    pub number: i32,
    /// The input.
    pub input: Value,
    /// As in [`EntityCall::ending`].
    pub ending: StopToken,
}

/// The input is private.
impl fmt::Debug for ActivityCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActivityCall")
            .field("instance", &self.instance)
            .field("name", &self.name)
            .field("number", &self.number)
            .finish_non_exhaustive()
    }
}

/// The code of a step.
pub trait ActivityHandler: Send + Sync {
    /// Does the step.
    fn call(&self, call: ActivityCall) -> BoxFuture<'_, Result<Value, Fault>>;
}

impl<F> ActivityHandler for F
where
    F: Fn(ActivityCall) -> BoxFuture<'static, Result<Value, Fault>> + Send + Sync,
{
    fn call(&self, call: ActivityCall) -> BoxFuture<'_, Result<Value, Fault>> {
        self(call)
    }
}
