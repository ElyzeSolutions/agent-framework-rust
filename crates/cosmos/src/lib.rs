//! Chat history, memory and checkpoints in Azure Cosmos DB for Agent Framework for Rust.
//!
//! - [`CosmosHistory`] keeps the messages of conversations. The Python version reads and writes the same documents.
//! - [`CosmosMemory`] gives an agent what it learned about a person in other conversations.
//! - `CosmosCheckpointStorage`, with the feature `checkpoints`, keeps the checkpoints of workflows.
//!
//! All use the traits [`CosmosClient`] and [`Container`]. [`RestClient`] is the ready implementation.
//!
//! The id of a session and the id of a user choose a partition. They are not a proof of a right: the program checks who asks before
//! it opens a session.

#[cfg(feature = "checkpoints")]
mod checkpoint;
mod client;
mod connect;
mod environment;
mod error;
mod exact;
mod history;
mod limits;
mod memory;
mod owner;
mod rest;

pub use agent_framework_core::Environment;
#[cfg(feature = "checkpoints")]
pub use checkpoint::{CosmosCheckpointStorage, CosmosCheckpointStorageBuilder};
pub use client::{
    Container, ContainerSpec, CosmosClient, ItemResult, Operation, PartitionKey, Query, Scope,
};
pub use error::{CosmosError, CosmosErrorKind};
pub use history::{CosmosHistory, CosmosHistoryBuilder};
pub use memory::{
    Cadence, ClientFactory, CosmosMemory, CosmosMemoryBuilder, DEFAULT_CONTEXT_PROMPT, Embedder,
    FoundryEmbedder, Memory, MemoryClient, MemoryConnection, MemoryJob, MemoryKind,
    MemoryProcessor, MemorySearch, MemoryStep, MemoryStore, MemoryTurn, format_memories,
};
pub use owner::Owner;
pub use rest::{
    AccountKey, COSMOS_SCOPE, Credential, RestClient, SignedTransport, TokenCredential,
};

use agent_framework_core::telemetry::PRODUCT;
