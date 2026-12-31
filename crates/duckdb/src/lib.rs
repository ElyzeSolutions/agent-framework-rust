//! A vector store in `DuckDB`: a database in one file, without a server.
//!
//! Each collection is a table, and each field is a column. A search compares all vectors that pass the filter. The store never changes a
//! table that is there.
//!
//! ```no_run
//! use agent_framework_duckdb::DuckDbStore;
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Metric};
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! // Without an address the database is the file `agent-framework.duckdb` in the current folder.
//! let store = DuckDbStore::builder().connection_string("notes.duckdb").build()?;
//! let definition = Definition::new([
//!     Field::key("id", FieldType::Uuid).auto_generated(),
//!     Field::data("text", FieldType::Text),
//!     Field::vector("vector", 1536).metric(Metric::CosineSimilarity),
//! ])?;
//! let notes = Collection::<serde_json::Value>::open(&store, "notes", definition)?;
//! notes.ensure_exists().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # The driver
//!
//! `DuckDB` is a library of C++. The crate has it only with the feature `driver`, and then the program chooses where the library comes from:
//!
//! - The program compiles it. This takes many minutes. JSON is an extension, and fields with lists or JSON need it:
//!   `duckdb = { version = "1.20001", features = ["bundled", "json"] }`
//! - The program links a library that is there. The variable `DUCKDB_LIB_DIR` has its folder at the build.
//!
//! Without the feature, the program gives its own driver with [`DuckDbStoreBuilder::opener`].
//!
//! # Limits
//!
//! - All operations use one connection on one thread, one after the other.
//! - A cosine field refuses a vector with only zeros.
//! - A filter cannot ask for an item of a list or for equal JSON, only whether the field is null.
//!
//! The store has no provider options.

mod builder;
mod connection;
mod dialect;
#[cfg(feature = "driver")]
mod driver;
mod worker;

use agent_framework_sql::sql_store;

pub use builder::DuckDbStoreBuilder;
pub use connection::{Config, Connection};
#[cfg(feature = "driver")]
pub use driver::DatabaseError;

sql_store! {
    /// The tables of one `DuckDB` database.
    ///
    /// A clone uses the same connection. It opens with the first operation.
    pub struct DuckDbStore;
}

impl DuckDbStore {
    /// Starts a new store.
    #[must_use]
    pub fn builder() -> DuckDbStoreBuilder {
        DuckDbStoreBuilder::default()
    }
}

// Crates of others, for their types in this interface. The README names the versions.
#[cfg(feature = "driver")]
pub use duckdb;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
