//! A vector store in `PostgreSQL` with `pgvector`.
//!
//! Each collection is a table, and each field is a column. The schema and the extension `vector` must be there already: the store makes
//! tables and indexes, and nothing else. It never changes a table that is there.
//!
//! ```no_run
//! use agent_framework_postgres::PostgresStore;
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, IndexKind, Metric};
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! // The address comes from the variable POSTGRES_CONNECTION_STRING.
//! let store = PostgresStore::builder().schema("notes").build()?;
//! let definition = Definition::new([
//!     Field::key("id", FieldType::Uuid).auto_generated(),
//!     Field::data("text", FieldType::Text),
//!     Field::vector("vector", 1536).metric(Metric::CosineSimilarity).index(IndexKind::Hnsw),
//! ])?;
//! let notes = Collection::<serde_json::Value>::open(&store, "notes", definition)?;
//! notes.ensure_exists().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Options
//!
//! | Where | Name | Meaning |
//! | --- | --- | --- |
//! | vector field | `postgres.vector_type` | `vector` or `halfvec`. A field with 16 bit floats is a `halfvec` without it. |
//! | vector field with `hnsw` | `postgres.m`, `postgres.ef_construction` | The size of the graph: 2 to 100, and `2 * m` to 1000. |
//! | vector field with `ivf_flat` | `postgres.lists` | The number of groups: 1 to 32768. |
//! | `ensure_exists` | `create_indexes` | `false` makes only the table. |
//! | search | `exact` | `true` compares all vectors, also when there is an index. |
//! | search | `hnsw_ef_search`, `ivfflat_probes` | How much of the index a search reads. |
//!
//! An `ivf_flat` index learns its groups from the vectors of the table. So make the table with `create_indexes: false`, write the vectors,
//! and call `ensure_exists` again.
//!
//! A search with an index can miss a match. The metadata `approximate` of the results says it.

mod builder;
mod dialect;
mod driver;
mod index;
mod search;

use agent_framework_sql::sql_store;

pub use builder::PostgresStoreBuilder;
pub use driver::ServerError;

sql_store! {
    /// The tables of one schema of a `PostgreSQL` database.
    ///
    /// A clone uses the same connections. No connection opens before the first operation, and at most ten are open.
    pub struct PostgresStore;
}

impl PostgresStore {
    /// Starts a new store.
    #[must_use]
    pub fn builder() -> PostgresStoreBuilder {
        PostgresStoreBuilder::default()
    }
}

// Crates of others, for their types in this interface. The README names the versions.
pub use rustls;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
