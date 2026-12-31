//! A vector store in SQL Server 2025 and Azure SQL.
//!
//! Each collection is a table, and each field is a column. The schema must be there already: the store makes tables and indexes, and
//! nothing else. It never changes a table that is there. The server needs the type `VECTOR`.
//!
//! ```no_run
//! use agent_framework_sql_server::SqlServerStore;
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Metric};
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! // The address comes from the variable SQL_SERVER_CONNECTION_STRING.
//! let store = SqlServerStore::builder().schema("notes").build()?;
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
//! # Limits
//!
//! - A search compares all vectors that pass the filter. The store makes no vector index.
//! - A vector has 1 to 1998 numbers of 32 bits. The server writes them with 8 digits, so the last bit of a number can change.
//! - A text that is a key or has an index has at most 450 UTF-16 units, and a key does not end in a space.
//! - A field with a list or with JSON is a text for the server, so a filter can only ask whether it is null.
//! - The server puts UUIDs into an order of its own. It is the same each time.
//!
//! The store has no provider options.

mod builder;
mod dialect;
mod driver;

use agent_framework_sql::sql_store;

pub use builder::SqlServerStoreBuilder;
pub use driver::ServerError;

sql_store! {
    /// The tables of one schema of a SQL Server database.
    ///
    /// A clone uses the same connections. No connection opens before the first operation, and at most ten are open.
    pub struct SqlServerStore;
}

impl SqlServerStore {
    /// Starts a new store.
    #[must_use]
    pub fn builder() -> SqlServerStoreBuilder {
        SqlServerStoreBuilder::default()
    }
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
