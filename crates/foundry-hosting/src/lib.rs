//! Runs agents and workflows as hosted agents of Microsoft Foundry.
//!
//! The service starts a container for each session of a user and sends the requests of this user to it. This crate is the server in the
//! container:
//!
//! - [`FoundryServer`]: the routes and the headers that the service expects, and an end in order.
//! - [`HostConfig`]: what the service says at the start. [`LiveConfig`] also follows a restart from a kept memory.
//! - [`RequestContext`] and [`RequestScope`]: who asks. Both come from headers that only the service writes, never from the body.
//! - [`StateStores`]: the state store of the project, or files on your own machine.
//! - [`FoundrySessions`]: the sessions of an agent in this store. Two requests at the same time never mix.
//! - [`bind_hosted_user`] and [`hosted_user_id`]: the user that a saved session belongs to.
//! - [`WorkflowSource`], [`WorkflowStates`] and [`HostedWorkflowRun`]: a workflow for each request, and its saved state between them.
//! - [`OpenTurns`]: the turns that work now, so that the server waits for them at its end.
//! - [`issue_approvals`] and [`bind_approvals`]: a question to the user, which one answer closes.
//!
//! On your own machine the same program runs with files and without a sign-in.

mod address;
mod agent;
mod approvals;
mod config;
mod context;
mod failure;
mod hash;
pub mod headers;
mod open;
mod person;
mod refusal;
mod server;
mod sessions;
mod shutdown;
mod store;
mod uri;
mod workflow;

pub use agent::{AgentSource, ExtraFields, ParsedAgentRequest};
pub use approvals::{
    ApprovalReply, IssuedApproval, OpenApprovals, bind_approvals, close_approvals, issue_approvals,
    issue_approvals_as, prune_approvals, unanswered_approvals, waiting_approvals,
};
pub use config::{HostConfig, LiveConfig};
pub use context::{CallId, RequestContext, RequestScope};
pub use failure::log_failure;
pub use open::{OpenTurn, OpenTurns};
pub use person::{bind_hosted_user, hosted_user_id};
pub use refusal::{InvalidHostedRequest, RefusalKind, SessionConflict, is_session_conflict};
pub use server::{
    ErrorSource, FoundryServer, Protocol, RestoredSession, error_response, request_context,
};
pub use sessions::{
    FoundrySessionStore, FoundrySessions, SessionStores, SharedSessions, session_key,
};
pub use store::{
    HttpStateStores, KeyPage, LocalStateStores, MemoryStateStores, ProjectStorage, StateItem,
    StateStore, StateStores, StorageRequest, StoreError, StoreErrorKind, StoreResult, WriteRule,
};
pub use uri::{Disallowed, UriPolicy};
pub use workflow::{
    CheckpointStores, ConflictKind, FoundryCheckpointStore, FoundryCheckpoints, HostedWorkflowRun,
    TurnAction, TurnRequest, WorkflowConflict, WorkflowEvents, WorkflowSource, WorkflowStates,
    WorkflowTurn, public_output,
};

// Crates of others, for their types in this interface. The README names the versions.
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
