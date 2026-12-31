//! Durable agents and workflows as an Azure Functions app.
//!
//! The program is a custom handler: the Functions host starts it and sends it each trigger over HTTP.
//!
//! - [`AgentCall`], [`WorkflowCall`], [`McpCall`]: what a caller sends.
//! - [`HttpReply`]: what the caller gets.
//! - [`RoutePrefix`], [`WorkflowRoutes`]: the addresses of the functions.
//! - [`FunctionDefinition`], [`host_json`]: the files for the Functions host.
//! - [`RequestError`]: a request that the app refuses.

mod answer;
mod error;
mod host;
mod manifest;
mod mcp;
mod request;
mod routes;

pub use answer::HttpReply;
pub use error::RequestError;
pub use manifest::{AuthLevel, FunctionDefinition, host_json};
pub use mcp::McpCall;
pub use request::{AgentCall, AnswerFormat, HttpRequest, Refusal, WorkflowCall};
pub use routes::{RoutePrefix, WorkflowRoutes, split_request_url};
