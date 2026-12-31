//! A vector store in Oracle AI Database 26ai.
//!
//! Each collection is a table in the schema of the user, and each field is a column. The store makes and deletes tables, and nothing else.
//! It never changes a table that is there. The server needs the type `VECTOR`, which came with the version 23.
//!
//! ```no_run
//! use agent_framework_oracle::OracleStore;
//! use agent_framework_vectors::{Collection, Definition, Field, FieldType, Metric};
//!
//! # async fn run() -> agent_framework_types::Result<()> {
//! // The password comes from the variable ORACLE_PASSWORD.
//! let store = OracleStore::builder().dsn("localhost:1521/FREEPDB1").user("notes").build()?;
//! let definition = Definition::new([
//!     Field::key("id", FieldType::Uuid),
//!     Field::data("text", FieldType::Text),
//!     Field::vector("vector", 1536).metric(Metric::CosineSimilarity),
//! ])?;
//! let notes = Collection::<serde_json::Value>::open(&store, "NOTES", definition)?;
//! notes.ensure_exists().await?;
//! # Ok(())
//! # }
//! ```
//!
//! # Limits
//!
//! - A field has a text, a whole number, a number or a flag. A key is a text, a whole number or a UUID, and the program gives it.
//! - An empty text is an error, because the server keeps it as null. A text has at most 4000 bytes in UTF-8, and a text that is a key 512.
//! - A definition needs a vector. A search compares all vectors that pass the filter: the store makes no index.
//!
//! The store has no provider options.
//!
//! # The driver
//!
//! The driver is the crate `oracledb` of Oracle. It is pure Rust and needs no client library. It blocks, so each connection has a thread of
//! its own. A program that needs more of its options opens the connections itself with [`OracleStoreBuilder::opener`].
//!
//! The driver has a switch for its authors: with the variable `RSO_DEBUG_PACKETS` it prints all that goes to the server and back, with the
//! values of the records. Do not set it in production.

mod builder;
mod connection;
mod database;
mod dialect;
mod driver;
mod login;

use agent_framework_sql::sql_store;

pub use builder::OracleStoreBuilder;
pub use connection::Connection;
pub use driver::OracleError;
pub use login::{AccessToken, Login};

sql_store! {
    /// The tables of one user of an Oracle database.
    ///
    /// A clone uses the same connections. No connection opens before the first operation.
    pub struct OracleStore;
}

impl OracleStore {
    /// Starts a new store.
    #[must_use]
    pub fn builder() -> OracleStoreBuilder {
        OracleStoreBuilder::default()
    }
}

// Crates of others, for their types in this interface. The README names the versions.
pub use oracledb;

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
