//! Sessions of Agent Framework for Rust in Azure Blob Storage.
//!
//! ```no_run
//! use std::sync::Arc;
//!
//! use agent_framework_azure_storage::{BlobCredential, BlobSessionStore};
//! use agent_framework_core::Agent;
//! use agent_framework_core::types::Result;
//! use agent_framework_hosting::AgentState;
//! use agent_framework_transport::TokenCredential;
//!
//! # fn example(agent: impl Agent + 'static, identity: impl TokenCredential + 'static) -> Result<AgentState> {
//! let address = "https://<account>.blob.core.windows.net";
//! let store = BlobSessionStore::connect(address, "agent-sessions", BlobCredential::token(identity))?;
//! Ok(AgentState::new(agent).sessions(Arc::new(store)))
//! # }
//! ```

mod blobs;
mod credential;
mod name;
mod store;

pub use credential::{BlobCredential, STORAGE_SCOPE};
pub use store::{BlobSessionStore, SessionChanged};

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
