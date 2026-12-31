//! Chat history, memory, checkpoints and vectors in Azure Cosmos DB for Agent Framework for Rust.
//!
//! - [`CosmosHistory`] keeps the messages of conversations. The Python version reads and writes the same documents.
//! - [`CosmosMemory`] gives an agent what it learned about a person in other conversations.
//! - [`CosmosStore`] keeps records with vectors, for the collections of `agent-framework-rust-vectors` (feature `vectors`).
//! - `CosmosCheckpointStorage` keeps the checkpoints of workflows (feature `checkpoints`).
//! - `CosmosJournal` keeps the notes about unfinished durable turns (feature `journal`).
//!
//! All of them use the traits [`CosmosClient`] and [`Container`]. [`RestClient`] is the ready implementation.
//!
//! The id of a session and the id of a user choose a partition. They are not a proof of a right: the program checks who asks before
//! it opens a session.

mod ascii;
#[cfg(feature = "checkpoints")]
mod checkpoint;
mod client;
mod connect;
mod environment;
mod error;
mod exact;
mod history;
#[cfg(feature = "journal")]
mod journal;
mod limits;
mod memory;
mod owner;
mod rest;
#[cfg(feature = "vectors")]
mod vectors;

pub use agent_framework_core::Environment;
#[cfg(feature = "checkpoints")]
pub use checkpoint::{CosmosCheckpointStorage, CosmosCheckpointStorageBuilder};
pub use client::{
    Answer, Container, ContainerSpec, CosmosClient, ItemResult, Operation, PartitionKey, Query,
    RowOrder, Rows, Scope,
};
pub use error::{CosmosError, CosmosErrorKind};
pub use history::{CosmosHistory, CosmosHistoryBuilder};
#[cfg(feature = "journal")]
pub use journal::{CosmosJournal, CosmosJournalBuilder};
pub use memory::{
    Cadence, ClientFactory, CosmosMemory, CosmosMemoryBuilder, DEFAULT_CONTEXT_PROMPT, Embedder,
    FoundryEmbedder, Memory, MemoryClient, MemoryConnection, MemoryJob, MemoryKind,
    MemoryProcessor, MemorySearch, MemoryStep, MemoryStore, MemoryTurn, format_memories,
};
pub use owner::DataOwner;
pub use rest::{
    AccountKey, COSMOS_SCOPE, Credential, RestClient, SignedTransport, TokenCredential,
};

#[cfg(feature = "vectors")]
pub use vectors::{CosmosSettings, CosmosStore};

use agent_framework_core::telemetry::PRODUCT;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
