//! The client of the Anthropic Messages API for Agent Framework for Rust.
//!
//! - `client`: the client, its settings, and one call. It goes to the Claude API, to Microsoft Foundry, to Amazon Bedrock or to
//!   Google Vertex AI.
//! - `request`: messages and options become the body of a request.
//! - `response`: the body of an answer, or its events, become an answer of the framework.

pub mod client;
pub mod request;
pub mod response;

/// The namespace of this provider in the open properties of a content or a tool.
pub(crate) const NAMESPACE: &str = "anthropic";
/// What a server tool sent beside its call or its result. A later request must have it again.
pub(crate) const SERVER_TOOL_BLOCK: &str = "server_tool_block";
/// Whether a tool of an MCP server failed.
pub(crate) const MCP_IS_ERROR: &str = "mcp_tool_result_is_error";
/// The type of the block that a reasoning comes from: `thinking` or `redacted_thinking`.
pub(crate) const REASONING_BLOCK: &str = "reasoning_block";
/// A block that the framework has no type for, as the service sent it.
pub(crate) const BLOCK: &str = "block";

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
