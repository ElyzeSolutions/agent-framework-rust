//! Offers agents and workflows as tools of a server of the Model Context Protocol.
//!
//! - [`AgentMcpTool`]: an agent as one tool. It describes the tool, checks the arguments, runs the agent and converts the answer.
//! - `WorkflowMcpTool`: the same for a workflow, with the feature `workflows`.
//! - [`AgentMcpServer`]: a server with such tools, for each transport of [`rmcp`]. The feature `axum` adds its router.
//! - [`mcp_to_run`] and [`mcp_from_run`]: the conversions alone, for a program with a server of its own.
//!
//! An agent as a server for one person, for example over standard input and output:
//!
//! ```
//! use agent_framework_core::Agent;
//! use agent_framework_core::types::Result;
//! use agent_framework_hosting::Owner;
//! use agent_framework_hosting_mcp::{AgentMcpServer, McpOwnerRule};
//!
//! fn server(agent: impl Agent + 'static) -> Result<AgentMcpServer> {
//!     AgentMcpServer::of_agent(agent, McpOwnerRule::one(Owner::new("me")?))
//! }
//! ```
//!
//! With `rmcp::ServiceExt::serve` it then talks over `rmcp::transport::stdio()`.
//!
//! A tool with a conversation and more arguments:
//!
//! ```
//! use agent_framework_core::Agent;
//! use agent_framework_core::types::Result;
//! use agent_framework_hosting::{AgentState, Owner};
//! use agent_framework_hosting_mcp::{AgentMcpServer, AgentMcpTool, McpOwnerRule};
//! use serde_json::json;
//!
//! fn server(agent: impl Agent + 'static) -> Result<AgentMcpServer> {
//!     let tool = AgentMcpTool::builder(AgentState::new(agent))
//!         .name("research")
//!         .parameter("conversation", json!({"type": "string"}))
//!         .session_parameter("conversation")
//!         .build()?;
//!     AgentMcpServer::new([tool], McpOwnerRule::one(Owner::new("me")?))
//! }
//! ```

mod convert;
mod error;
mod log;
mod schema;
mod server;
mod tool;
#[cfg(feature = "axum")]
mod web;
#[cfg(feature = "workflows")]
mod workflow;

pub use convert::{mcp_from_messages, mcp_from_run, mcp_to_run};
/// The implementation of the protocol whose types are in the interface of this crate.
pub use rmcp;
pub use server::{AgentMcpServer, McpOwnerRule, McpTool};
pub use tool::{AgentMcpTool, AgentMcpToolBuilder};
#[cfg(feature = "axum")]
pub use web::McpHosts;
#[cfg(feature = "workflows")]
pub use workflow::{WorkflowMcpTool, WorkflowMcpToolBuilder, mcp_from_workflow};

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "axum")]
pub use axum;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
