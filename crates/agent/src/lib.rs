//! Agents, and where their conversations are kept.
//!
//! - [`ChatAgent`]: a model with instructions, tools, providers and middleware. [`ToolSource`](agent_framework_core::ToolSource) gives it tools that it learns in a run, [`AgentTool`] makes a tool of an agent, and [`AgentClient`] a model client.
//! - [`Providers`]: loads the history, runs the context providers around a run, and saves the history.
//! - [`SessionHistory`] keeps the messages in the session, [`FileHistory`] keeps them in files.
//! - [`SessionStore`] keeps whole sessions between runs: [`MemorySessionStore`] and [`FileSessionStore`].
//! - [`RunClient`], [`RunHistory`] and [`RunToolSources`] change one run of an agent. They are values of the run.
//! - [`FilteredProvider`] decides which messages a context provider sees.
//! - [`SessionRoutes`] gives each session its own choice between several models.
//! - [`ProvidedAgent`] gives context providers to an agent that takes none itself.
//! - [`enqueue_messages`] gives a run a message while it works, and [`pending_approvals`] names what waits for a person.
//! - [`SaveGate`] holds the saves of a run back until a check allowed its answer.
//! - [`with_middleware`] and [`finish_run`]: help for an agent whose work happens in another program.
//!
//! The rules for a store of your own are in [`HistoryStore`](agent_framework_core::HistoryStore). [`new_messages`] finds what such a
//! store has already.

mod agent_client;
mod agent_tool;
mod chat;
pub mod files;
mod history;
mod outside;
mod provided;
mod providers;
mod session_routes;
mod store;

pub use agent_client::AgentClient;
pub use agent_framework_engine::{
    HeldSaves, STOPPED_ANSWER, SaveGate, SessionInbox, answer_to, enqueue_messages,
    pending_approval_ids, pending_approvals, pending_messages,
};
pub use agent_tool::{AgentTool, child_values};
pub use chat::{
    ChatAgent, ChatAgentBuilder, KeptQuestion, OwnKeys, RunClient, RunHistory, RunToolSources,
    SaveStoppedRuns, run_end,
};
pub use history::{FileHistory, SessionHistory, new_messages, remove_finished_approvals};
pub use outside::{finish_run, with_middleware};
pub use provided::ProvidedAgent;
pub use providers::{FilteredProvider, ForRun, HistoryMode, Providers, RunEnd, SavedPart};
pub use session_routes::{CurrentSession, SessionRoutes, SessionRoutesBuilder};
pub use store::{FileSessionStore, MemorySessionStore, SessionKey, SessionStore};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
