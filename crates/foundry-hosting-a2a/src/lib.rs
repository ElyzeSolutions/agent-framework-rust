//! The A2A protocol (Agent to Agent) for hosted agents of Microsoft Foundry.
//!
//! [`A2AHost`] is a [`Protocol`](agent_framework_foundry_hosting::Protocol) for a
//! [`FoundryServer`](agent_framework_foundry_hosting::FoundryServer). It answers JSON-RPC at `/a2a`, and shows the card of the agent at
//! `/a2a/.well-known/agent-card.json`. The service also uses both below `/invocations`.
//!
//! Each conversation (`contextId`) keeps one session of the agent. A task that needs an approval waits in the state `input-required`, and
//! the caller answers on the same task with one data part that decides everything:
//!
//! ```json
//! {"responses": {"apr_...": {"approved": true}}}
//! ```
//!
//! A task that needs a consent waits in the state `auth-required`. After the consent the caller sends its message again on this task.
//!
//! [`A2AWorkflowHost`] does the same for a workflow. It runs each task one time to its end, and gives all outputs as one artifact.
//!
//! Tasks and conversations belong to the user that the service names in its headers. Nothing in a message can change that.

mod asks;
mod caller;
mod card;
mod emit;
mod executor;
mod handler;
mod host;
mod install;
mod replies;
mod request;
mod routes;
mod runs;
mod shared;
mod snapshots;
mod state;
mod tasks;
mod turn;
mod workflow;

pub use host::A2AHost;
pub use request::HostedA2ARequest;
pub use workflow::A2AWorkflowHost;

/// All that a caller learns about a failure inside.
const FAILED: &str = "The agent could not complete the request.";

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
