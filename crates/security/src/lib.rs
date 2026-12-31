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

mod label;
mod message;
mod principals;
mod reference;
mod scope;
mod variables;

pub use label::{Confidentiality, Integrity, Label, combine};
pub use message::LabeledMessage;
pub use principals::{PRINCIPALS, Principals};
pub use reference::VariableReference;
pub use scope::Scope;
pub use variables::{Variable, VariableStore};
