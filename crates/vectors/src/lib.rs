//! Embeddings, vector stores, filters and search as a tool for Agent Framework for Rust.
//!
//! - [`embedding`]: the contract of an embedding client, with layers for a cache, logs and traces.
//! - [`Definition`]: what the records of a collection look like. A record is a normal Rust type with serde.
//! - [`Collection`]: writes, reads and searches records in any store.
//! - [`Filter`] and [`Param`]: conditions as data. A model can fill in only what the program allows.
//! - [`tools`]: search, get, upsert and delete as tools for a model.
//! - [`providers`]: a collection, a history or a memory for an agent.
//! - [`InMemoryStore`]: a store for tests and small programs.
//! - [`store`]: the contract for the author of a store. `conformance` has the tests that each store runs.
//!
//! ```
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Filter, InMemoryStore, Search};
//!
//! #[derive(serde::Serialize, serde::Deserialize)]
//! struct Note {
//!     id: String,
//!     topic: String,
//!     vector: Option<Vec<f32>>,
//! }
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! let definition = Definition::new([
//!     Field::key("id", FieldType::Text),
//!     Field::data("topic", FieldType::Text).indexed(),
//!     Field::vector("vector", 2),
//! ])?;
//! let store = InMemoryStore::new();
//! let notes: Collection<Note> = Collection::open(&store, "notes", definition)?;
//! notes.ensure_exists().await?;
//! let search = Search::vector([1.0, 0.0]).filter(Filter::eq("topic", "travel")).top(3);
//! for found in notes.search(search).await?.collect().await? {
//!     println!("{} {:?}", found.record.id, found.score);
//! }
//! # Ok(())
//! # }
//! ```

mod collection;
#[cfg(feature = "conformance")]
pub mod conformance;
mod definition;
pub mod embedding;
mod equal;
mod filter;
mod json;
mod key;
mod memory;
pub mod providers;
mod scalar;
pub mod store;
#[cfg(feature = "testing")]
pub mod testing;
pub mod tools;

pub use agent_framework_core::embedding::{Bits, Vector};
pub use collection::{
    Collection, EmbeddingChoice, Generate, GetOptions, List, Record, Search, UpsertOptions,
    VectorSearch,
};
pub use definition::{
    Definition, Element, Field, FieldKind, FieldType, IndexKind, Metric, VectorField,
};
pub use filter::{Filter, FilterValue, Operator, Param, ParamType};
pub use json::read_options;
pub use key::Key;
pub use memory::InMemoryStore;
pub use store::{Order, SearchMode, SearchResult, SearchResults};

// Crates of others, for their types in this interface. The README names the versions.
pub use uuid;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
