//! The A2A protocol (Agent to Agent) for Agent Framework for Rust.
//!
//! - [`A2AAgent`]: an agent on another machine. It is an [`Agent`](agent_framework_core::Agent) as each other one.
//!
//! The types of the protocol and the connections come from the SDK of the A2A project, in version 1.0 of the protocol. They are here
//! again as [`protocol`] and [`transport`].

mod convert;

#[cfg(feature = "client")]
mod client;

pub use a2a as protocol;
#[cfg(feature = "client")]
pub use a2a_client as transport;

#[cfg(feature = "client")]
pub use client::{A2AAgent, A2AAgentBuilder, RequestMetadata, Timeouts, input_request_id};
pub use convert::{
    A2A_METADATA, A2ASession, TaskToken, base64_of, contents_from_parts, message_to_a2a,
    parts_from_contents, role_of,
};

/// The key in the metadata of a request that has the forwarded values.
const FORWARDED: &str = "agent_framework";
