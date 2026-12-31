//! Chat history, memory and vectors in Azure Cosmos DB for Agent Framework for Rust.
//!
//! - [`CosmosHistory`] keeps the messages of conversations. The Python version reads and writes the same documents.
//! - [`CosmosMemory`] gives an agent what it learned about a person in other conversations.
//! - [`CosmosStore`] keeps records with vectors, for the collections of `agent-framework-rust-vectors` (feature `vectors`).
//!
//! All of them use the traits [`CosmosClient`] and [`Container`]. [`RestClient`] is the ready implementation.
//!
//! The id of a session and the id of a user choose a partition. They are not a proof of a right: the program checks who asks before
//! it opens a session.

mod ascii;
mod client;
mod environment;
mod error;
mod history;
mod memory;
mod rest;
mod time;
#[cfg(feature = "vectors")]
mod vectors;

pub use agent_framework_core::Environment;
pub use client::{
    Answer, Container, ContainerSpec, CosmosClient, ItemResult, Operation, PartitionKey, Query,
    RowOrder, Rows, Scope,
};
pub use error::{CosmosError, CosmosErrorKind};
pub use history::{CosmosHistory, CosmosHistoryBuilder, Owner};
pub use memory::{
    Cadence, ClientFactory, CosmosMemory, CosmosMemoryBuilder, DEFAULT_CONTEXT_PROMPT, Embedder,
    FoundryEmbedder, Memory, MemoryClient, MemoryConnection, MemoryJob, MemoryKind,
    MemoryProcessor, MemorySearch, MemoryStep, MemoryStore, MemoryTurn, format_memories,
};
pub use rest::{
    AccountKey, COSMOS_SCOPE, Credential, RestClient, SignedTransport, TokenCredential,
};

#[cfg(feature = "vectors")]
pub use vectors::{CosmosSettings, CosmosStore};

/// The name of the framework in requests.
const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
