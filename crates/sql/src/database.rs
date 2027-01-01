//! What a driver does.

use std::error::Error as StdError;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, Result};

use crate::statement::Statement;
use crate::value::{Row, SqlValue};

/// A database, through one driver.
///
/// A program can write its own one, for example around a pool that it has already. Then it opens the connections and closes them.
///
/// A driver gives its errors with [`driver_error`], and never puts a password or an address into a message.
pub trait Database: Send + Sync {
    /// Runs one statement on its own. When it fails, it changes nothing.
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>>;

    /// Takes a connection and starts a transaction.
    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>>;

    /// Closes the open connections. Work that runs comes to its end. A store calls it again when a caller stopped waiting for the end.
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// A transaction with its own connection.
///
/// When it is dropped without [`commit`](Self::commit), nothing of it stays in the database. That is so too when a caller stops in the
/// middle of a statement.
pub trait Transaction: Send {
    /// Runs a statement.
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>>;

    /// Runs the same text once for each list of values, in this order. Gives the rows of each run.
    ///
    /// A driver has its own version when it can do this without a wait for each answer.
    fn query_many<'a>(
        &'a mut self,
        text: &'a str,
        values: Vec<Vec<SqlValue>>,
    ) -> BoxFuture<'a, Result<Vec<Vec<Row>>>> {
        Box::pin(async move {
            let mut answers = Vec::with_capacity(values.len());
            for values in values {
                let text = text.to_owned();
                answers.push(self.query(&Statement { text, values }).await?);
            }
            Ok(answers)
        })
    }

    /// Keeps the changes.
    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<()>>;

    /// Takes the changes back, so that the connection can be used again.
    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<()>>;
}

/// The error for a failure of a driver. The error of the driver is its source.
pub fn driver_error(database: &str, error: impl Into<Box<dyn StdError + Send + Sync>>) -> Error {
    let text = format!("{database} operation failed; inspect the chained driver error.");
    Error::new(ErrorKind::Integration, text).with_source(error)
}
