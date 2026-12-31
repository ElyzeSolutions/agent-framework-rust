//! Security labels for Agent Framework for Rust.
//!
//! A text from outside can have instructions for the model, and private data must not leave. This crate does not try to find bad
//! texts. It keeps two facts about all data in a conversation, and it refuses a tool call when these facts do not allow it:
//!
//! - [`Integrity`]: can somebody outside have written it?
//! - [`Confidentiality`]: who may read it?
//!
//! What is unknown, unreadable or missing is refused, or it counts as untrusted. The model, a tool, a server and a client can only
//! make a [`Label`] stricter.

mod approval;
mod claim;
mod digest;
mod enforcer;
mod facts;
mod host_gate;
mod instructions;
mod label;
#[cfg(feature = "mcp")]
mod mcp;
mod memory;
mod message;
mod policy;
mod preflight;
mod principals;
mod provider;
mod reference;
mod references;
mod replay;
mod result;
mod run_watch;
mod scope;
mod strict_json;
mod tools;
mod tracker;
mod variables;
mod violation;

pub use enforcer::PolicyEnforcer;
pub use facts::{CallLabels, ResultLabels, Security};
pub use instructions::SECURITY_INSTRUCTIONS;
pub use label::{Confidentiality, Integrity, Label, combine};
#[cfg(feature = "mcp")]
pub use mcp::{McpLabels, ServerLabels};
pub use message::LabeledMessage;
pub use principals::{PRINCIPALS, Principals};
pub use provider::SecureAgent;
pub use reference::VariableReference;
pub use references::{Rewritten, RewrittenArguments};
pub use scope::Scope;
pub use tracker::LabelTracker;
pub use variables::{Variable, VariableStore};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
