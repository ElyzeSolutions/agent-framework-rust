//! Durable agents and workflows: a run continues after a restart of the program.
//!
//! - [`AgentSessionId`]: the address of one conversation.
//! - [`DurableSession`]: a session that knows its address.
//! - [`DurableRunRequest`]: what a caller sends to a durable agent.
//! - [`state`]: what the program saves for one conversation.
//! - [`Backend`]: the scheduler, or [`MemoryHub`] inside of this process.
//! - [`history`]: brings the conversation from the state to the agent and back.
//! - [`DurableAgent`]: an agent whose conversations are in entities.
//! - [`DurableClient`]: finds a durable agent and asks it.
//! - [`OrchestratedAgent`]: a durable agent as a step of an orchestration.
//! - [`live`]: what a program sees of a turn while it runs.
//! - [`Journal`]: notes about a turn that is not finished, so that no finished step runs again.
//! - [`retention`]: keeps the saved state below the limit of the backend.
//! - [`worker`]: the program that does the work.
//! - [`names`]: the names that the scheduler knows. They stay the same after a restart.

pub mod backend;
pub mod client;
mod entity;
pub mod history;
pub mod journal;
pub mod live;
pub mod names;
pub mod orchestration;
mod request;
pub mod retention;
mod sdk_gaps;
mod session;
pub mod state;
mod time;
pub mod worker;
pub mod workflow;

pub use backend::{Backend, MemoryHub, Scheduler};
pub use client::{DurableClient, Polling, RemoteAgent, RunAnswer, RunHandle};
pub use entity::{DurableAgent, FindProof, HistoryMode, OldProof};
pub use journal::{FileJournal, Journal, MemoryJournal};
pub use live::{LiveChannel, TurnInfo, TurnListener};
pub use names::{AddressVersion, AgentSessionId};
pub use orchestration::{Decision, Decisions, OrchestratedAgent};
pub use request::DurableRunRequest;
pub use retention::{Retention, RetentionMode, StateBudget, StateCapacityError};
pub use session::DurableSession;
pub use state::{ProofLimit, SavedState, SessionState};
pub use worker::{Runner, RunningWorker, Tasks, Worker};
pub use workflow::{DurableWorkflow, RunNews, WorkflowClient, WorkflowHandle};

/// The SDK of the scheduler, for its types in this interface.
pub use durabletask;

use agent_framework_core::types::{Error, ErrorKind};

/// A value that has the right type and a wrong content.
fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

// Crates of others, for their types in this interface. The README names the versions.
pub use anyhow;
pub use chrono;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
