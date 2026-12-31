//! Durable agents and workflows as an Azure Functions app.
//!
//! The program is a custom handler: the Functions host starts it and sends it each trigger over HTTP.
//!
//! - [`FunctionApp`]: the app with its agents and workflows. [`AppHandler`]: the same app when it runs.
//! - [`AgentCall`], [`WorkflowCall`], [`McpCall`]: what a caller sends.
//! - [`HttpReply`]: what the caller gets.
//! - [`RoutePrefix`], [`WorkflowRoutes`]: the addresses of the functions. [`WorkflowLinks`]: the ones that a step sends to a person.
//! - [`FunctionDefinition`], [`host_json`]: the files for the Functions host.
//! - [`RequestError`]: a request that the app refuses.
//! - [`AppSettings::owner`]: whose conversation and whose run it is. Without it, the key of the function is the only check.

mod answer;
mod app;
mod error;
mod handler;
mod host;
mod links;
mod manifest;
mod mcp;
mod request;
mod routes;

pub use answer::HttpReply;
pub use app::{AgentOptions, AppSettings, Configure, FunctionApp, WorkflowOptions};
pub use error::RequestError;
pub use handler::AppHandler;
pub use links::WorkflowLinks;
pub use manifest::{AuthLevel, FunctionDefinition, host_json};
pub use mcp::McpCall;
pub use request::{AgentCall, AnswerFormat, HttpRequest, Refusal, WorkflowCall};
pub use routes::{RoutePrefix, WorkflowRoutes, split_request_url};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
