//! Long-term memory with Mem0 for Agent Framework for Rust.
//!
//! [`Mem0Provider`] gives a run what Mem0 learned in earlier conversations, and lets Mem0 learn from the answer. [`Mem0Client`] talks
//! to the service: the platform of Mem0, or a server of your own.
//!
//! ```no_run
//! # use agent_framework_mem0::{Mem0Client, Mem0Provider, MemoryScope};
//! # fn show(key: &str) -> agent_framework_core::types::Result<()> {
//! let memory = Mem0Provider::new(Mem0Client::platform(key)?)
//!     .store_for(MemoryScope::user("alice"))
//!     .search_for(MemoryScope::user("alice"));
//! # Ok(())
//! # }
//! ```
//!
//! What people write goes to the service, and what the service returns goes to the model as a message of a person. So use a service
//! that you trust. An id in a scope is not a proof of a right: the program checks who asks.

mod client;
mod log;
mod memory;
mod provider;
mod scope;

pub use client::{Mem0Client, Mem0Service, PLATFORM_ADDRESS};
pub use log::LogText;
pub use memory::Memory;
pub use provider::{DEFAULT_CONTEXT_PROMPT, DEFAULT_ID, Mem0Provider};
pub use scope::{MemoryScope, MemoryScopes};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
