//! The A2A protocol (Agent to Agent) for Agent Framework for Rust.
//!
//! - [`A2AAgent`]: an agent on another machine. It is an [`Agent`](agent_framework_core::Agent) as each other one.
//!
//! - [`A2AServer`]: offers an agent to others over HTTP. [`A2AExecutor`] is the part that runs the agent, for a server of your own.
//!
//! - [`a2a_to_run`], [`a2a_from_run`] and [`CardBuilder`]: the same conversions for a server that the program writes itself.
//!   With the feature `workflows` also for a workflow: `a2a_to_workflow`, `a2a_from_workflow` and `CardBuilder::of_workflow`.
//!
//! The types of the protocol and the connections come from the SDK of the A2A project, in version 1.0 of the protocol. They are here
//! again as [`protocol`], [`transport`] and [`server`].

mod convert;

#[cfg(feature = "client")]
mod client;
#[cfg(feature = "hosting")]
mod hosting;
#[cfg(feature = "server")]
mod serve;

pub use a2a as protocol;
#[cfg(feature = "client")]
pub use a2a_client as transport;
#[cfg(feature = "server")]
pub use a2a_server as server;

#[cfg(feature = "client")]
pub use client::{A2AAgent, A2AAgentBuilder, RequestMetadata, Timeouts, input_request_id};
pub use convert::{
    A2A_METADATA, A2ASession, TaskToken, base64_of, contents_from_parts, message_to_a2a,
    parts_from_contents, role_of,
};
#[cfg(feature = "hosting")]
pub use hosting::{
    A2AValue, CardBuilder, Modes, RunOutput, ValueKind, a2a_from_run, a2a_from_values,
    a2a_to_input, a2a_to_run, a2a_to_value,
};
#[cfg(feature = "workflows")]
pub use hosting::{a2a_from_workflow, a2a_to_workflow};
#[cfg(feature = "server")]
pub use serve::{
    A2AExecutor, A2AExecutorBuilder, A2ARequest, A2AServer, A2AServerBuilder, AnswerItem, Answers,
    ArtifactWriter, EventWriter, IsolatedTaskStore, MemoryTaskStore, OwnedTaskStore, TaskPlace,
};

/// The key in the metadata of a request that has the forwarded values.
#[cfg(any(feature = "client", feature = "server"))]
const FORWARDED: &str = "agent_framework";

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "server")]
pub use axum;
#[cfg(feature = "client")]
pub use reqwest;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
