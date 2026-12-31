//! What the store needs from a driver.

use std::collections::BTreeMap;
use std::error::Error as StdError;

use agent_framework_core::Secret;
use agent_framework_sql::{Row, Statement};
use agent_framework_types::Result;

/// The options of `DuckDB` by their names, for example `threads`. A value can be a password.
pub type Config = BTreeMap<String, Secret>;

/// An open connection. It stays on one thread from its start to its end, so it can block.
///
/// A driver gives its errors with [`driver_error`](agent_framework_sql::driver_error), and never puts a value of a record into a message.
pub trait Connection {
    /// Runs one statement. The placeholders are `$1`, `$2` and so on.
    ///
    /// # Errors
    ///
    /// The statement fails.
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>>;
}

/// Opens a connection. The store never shows its error, because it can quote the address.
pub(crate) type Open = dyn Fn(&Secret, &Config) -> Result<Box<dyn Connection>, Box<dyn StdError + Send + Sync>>
    + Send
    + Sync;
