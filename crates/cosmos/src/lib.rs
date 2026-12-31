//! Chat history and memory in Azure Cosmos DB for Agent Framework for Rust.
//!
//! - [`CosmosHistory`] keeps the messages of conversations. The Python version reads and writes the same documents.
//!
//! It uses the traits [`CosmosClient`] and [`Container`]. [`RestClient`] is the ready implementation.
//!
//! The id of a session and the id of a user choose a partition. They are not a proof of a right: the program checks who asks before
//! it opens a session.

mod client;
mod environment;
mod error;
mod history;
mod overlap;
mod rest;
mod time;

pub use client::{
    Container, ContainerSpec, CosmosClient, ItemResult, Operation, PartitionKey, Query, Scope,
};
pub use environment::Environment;
pub use error::{CosmosError, CosmosErrorKind};
pub use history::{CosmosHistory, CosmosHistoryBuilder, Owner};
pub use rest::{
    AccountKey, COSMOS_SCOPE, Credential, RestClient, SignedTransport, TokenCredential,
};

/// The name of the framework in requests.
const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
