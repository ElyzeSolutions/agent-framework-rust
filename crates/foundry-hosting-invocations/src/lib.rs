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
//! The session belongs to the user and the sandbox that the service names in its headers. Nothing in the body can change them.

mod consent;
mod failure;
mod frames;
mod host;
mod open;
mod parse;
mod projection;
mod request;
mod routes;
mod turn;

pub use host::InvocationsHost;
pub use request::InvocationRequest;
