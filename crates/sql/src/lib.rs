//! What the vector stores for SQL databases share.
//!
//! A program uses one of the store crates, for example `agent-framework-rust-postgres`. This crate is for the author of such a store:
//!
//! - [`SqlStore`]: a complete [`VectorStore`](agent_framework_vectors::store::VectorStore). It writes the statements, reads the rows, and
//!   keeps the rules for null, order, pages and scores.
//! - [`Dialect`]: what is different in the text of one database.
//! - [`Database`] and [`Transaction`]: the driver. They are small, so a test needs no database.
//! - [`Pool`]: open connections for a driver that has no pool.
//! - [`Blocking`]: a thread for a driver that blocks.
//!
//! No value ever gets into the text of a statement: only [`Writer::bind`] takes values, and it gives back a placeholder.

mod blocking;
mod client;
mod collection;
mod database;
mod decode;
mod dialect;
mod encode;
mod filter;
mod number;
mod pool;
mod settings;
mod statement;
mod store;
mod table;
#[cfg(feature = "testing")]
pub mod testing;
mod value;

pub use blocking::{Answer, Blocking};
pub use database::{Database, Transaction, driver_error};
pub use dialect::{Comparison, Dialect, Scored, SearchPlan, Slot, Step, Upsert, no_options};
pub use encode::needs_type;
pub use filter::translate;
pub use pool::{Connector, Lease, Pool};
pub use settings::{Places, address, not_empty};
pub use statement::{Statement, Writer};
pub use store::SqlStore;
pub use table::{Column, Table, short_name};
pub use value::{Row, SqlValue};

/// The names that [`sql_store!`] needs.
#[doc(hidden)]
pub mod macros {
    pub use agent_framework_core::BoxFuture;
    pub use agent_framework_types::{JsonMap, Result};
    pub use agent_framework_vectors::Definition;
    pub use agent_framework_vectors::store::{RawCollection, VectorStore};
}

/// The example of the README compiles.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
