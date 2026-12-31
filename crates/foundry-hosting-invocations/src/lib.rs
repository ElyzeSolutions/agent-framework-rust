//! The Invocations protocol for hosted agents of Microsoft Foundry.
//!
//! [`InvocationsHost`] is a [`Protocol`](agent_framework_foundry_hosting::Protocol) for a
//! [`FoundryServer`](agent_framework_foundry_hosting::FoundryServer). A caller sends one turn to `POST /invocations`:
//!
//! ```json
//! {"messages": "Delete the old file.", "stream": false}
//! ```
//!
//! The answer is `{"response": "..."}`, or a stream of the events `delta`, `request_info` and `done`. When the agent asks for an
//! approval, the answer also has `requests`, and the next turn answers all of them:
//!
//! ```json
//! {"responses": {"apr_...": {"approved": true}}}
//! ```
//!
//! For another form of the body, give the host a parser of your own.
//!
//! [`InvocationsWorkflowHost`] does the same for a workflow. Its answer is the list of all outputs and questions.
//!
//! The session belongs to the user and the sandbox that the service names in its headers. Nothing in the body can change them.

mod answer;
mod common;
mod failure;
mod frames;
mod host;
mod parse;
mod projection;
mod request;
mod routes;
mod turn;
mod workflow;

pub use host::InvocationsHost;
pub use request::InvocationRequest;
pub use workflow::InvocationsWorkflowHost;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
