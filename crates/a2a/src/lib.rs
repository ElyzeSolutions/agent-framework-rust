//! The A2A protocol (Agent to Agent) for Agent Framework for Rust.
//!
//! - [`A2AAgent`]: an agent on another machine. It is an [`Agent`](agent_framework_core::Agent) as each other one.
//!
//! - [`A2AServer`]: offers an agent to others over HTTP. [`A2AExecutor`] is the part that runs the agent, for a server of your own.
//!
//! The types of the protocol and the connections come from the SDK of the A2A project, in version 1.0 of the protocol. They are here
//! again as [`protocol`], [`transport`] and [`server`].

mod convert;

#[cfg(feature = "client")]
mod client;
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
#[cfg(feature = "server")]
pub use serve::{
    A2AExecutor, A2AExecutorBuilder, A2ARequest, A2AServer, A2AServerBuilder, AnswerItem, Answers,
    ArtifactWriter, EventWriter, IsolatedTaskStore, TaskPlace,
};

/// The key in the metadata of a request that has the forwarded values.
const FORWARDED: &str = "agent_framework";
