//! Offers agents and workflows as tools of a server of the Model Context Protocol.
//!
//! - [`AgentMcpTool`]: an agent as one tool. It describes the tool, checks the arguments, runs the agent and converts the answer.
//! - `WorkflowMcpTool`: the same for a workflow, with the feature `workflows`.
//! - [`AgentMcpServer`]: a server with such tools, for each transport of [`rmcp`]. The feature `axum` adds its router.
//! - [`mcp_to_run`] and [`mcp_from_run`]: the conversions alone, for a program with a server of its own.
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
//!     // This server talks to one person over standard input and output.
//!     let me = Owner::new("me")?;
//!     AgentMcpServer::new([tool], McpOwnerRule::new(move |_| Some(me.clone())))
//! }
//! ```

mod convert;
mod error;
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

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
