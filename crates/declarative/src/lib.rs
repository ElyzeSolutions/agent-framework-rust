//! Agents and workflows from YAML for Agent Framework.
//!
//! A definition is input from outside. It names a client, a tool or a value, and the program decides what stands behind the name. So a
//! definition never starts a program, never reads a file, and never sees a variable of the environment that the program did not allow.

mod action;
mod definition;
mod factory;
mod formula;
mod http;
mod mcp;
mod message;
mod state;
mod value;
mod workflow;
mod yaml;

pub use action::{
    AgentExternalInputRequest, AgentExternalInputResponse, ExternalInputRequest,
    ExternalInputResponse, FunctionCallRequest, FunctionCallResponse, McpToolApprovalRequest,
    ToolApprovalRequest, ToolApprovalResponse,
};
pub use definition::{
    AgentDefinition, AgentManifest, AllowedValues, ApprovalMode, Binding, ConnectionDefinition,
    ConnectionKind, Definition, EnvironmentVariable, FileSearch, Format, McpServerDefinition,
    ModelDefinition, ModelOptions, Parser, Property, PropertySchema, ProtocolVersion, Resource,
    ResourceKind, Template, ToolDefinition, ToolKind,
};
pub use factory::{AgentFactory, ClientRequest};
pub use formula::{
    Formula, FormulaClock, FormulaError, FormulaErrorKind, FormulaLimits, FormulaRandom,
};
pub use http::{
    DefaultHttpRequestHandler, HttpClient, HttpRequestHandler, HttpRequestInfo, HttpRequestResult,
};
#[cfg(feature = "mcp")]
pub use mcp::DefaultMcpToolHandler;
pub use mcp::{McpToolHandler, McpToolInvocation, McpToolResult};
pub use state::{StateLimits, WorkflowState};
pub use value::{Number, Record, Value};
pub use workflow::{WorkflowDefinition, WorkflowFactory};
pub use yaml::from_yaml;

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "http")]
pub use reqwest;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
