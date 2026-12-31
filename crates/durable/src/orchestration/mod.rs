//! Durable agents in an orchestration.
//!
//! The code of an orchestration runs again from its start after each step, and the scheduler gives it the old results. So all here
//! takes its time and its ids from the orchestration. Each method gives the errors of the SDK back as they are: one of them only says
//! that the orchestration must wait. Send every error on with `?`.

pub(crate) mod agent;
mod decided;
mod decision;
pub(crate) mod ready;
mod together;

pub use agent::OrchestratedAgent;
pub use decided::{AfterWait, DecidedEnd, DecidedRun, Decisions, RunStatus};
pub use decision::{CANCEL, DECISION, Decision, OpenRequest};
pub use ready::register_decided_runs;
pub use together::{AgentCall, ask_all};
