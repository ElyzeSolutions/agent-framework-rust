//! What each server around an agent needs, without a web framework.
//!
//! - [`Owner`]: who asks. The program finds it in the sign-in of each request. There is no owner that everybody shares.
//! - [`AgentState`]: the agent, and the sessions of its conversations. Runs in one conversation wait for each other.
//! - [`Work`]: a run in a task of its own. It stops when nobody reads it, and it still saves its session.
//! - [`Journal`]: the events of an answer that goes on without a reader. A reader can come back and read on.
//! - [`Shelf`]: values in memory with a limit.
//! - [`options`]: reads the options of a run from JSON.
//! - [`HostError`]: an error for the caller. It never has the reason of a failed run.
//!
//! The feature `workflows` adds `WorkflowState`: a workflow, and the checkpoints of its conversations.
//!
//! The feature `axum` adds [`web`]: the owner of a request, limits of bodies, and events as an answer.

mod agents;
mod error;
mod ids;
mod journal;
pub mod options;
mod owner;
mod restarts;
mod seats;
mod sessions;
mod shelf;
pub mod sse;
mod state;
mod turns;
#[cfg(feature = "axum")]
pub mod web;
mod work;
#[cfg(feature = "workflows")]
mod workflow;

pub use agents::Agents;
pub use error::{HostError, HostResult};
pub use ids::{IdGenerator, new_id};
pub use journal::{Journal, JournalReader, Missed};
pub use owner::{Owner, scoped_session_key};
pub use seats::{Seat, Seats};
pub use sessions::{RecentSessions, json_bytes};
pub use shelf::{Shelf, ShelfLimits};
pub use state::{AgentState, OpenSession, unless_stopped};
pub use turns::{TurnGuard, Turns};
pub use work::{Outlet, StopAtDrop, Work};
#[cfg(feature = "workflows")]
pub use workflow::{OpenWorkflow, WorkflowState};

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "axum")]
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
