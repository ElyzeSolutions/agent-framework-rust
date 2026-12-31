//! What the store needs from a driver.

use agent_framework_sql::{Row, SqlValue, Statement};
use agent_framework_types::Result;

use crate::login::Login;

/// An open connection. It stays on one thread from its start to its end, so it can block.
///
/// It keeps no change before [`commit`](Self::commit). A driver gives its errors with
/// [`driver_error`](agent_framework_sql::driver_error) and an [`OracleError`](crate::OracleError) as the source, and never puts a value of a
/// record into a message.
pub trait Connection {
    /// Runs one statement. The placeholders are `:1`, `:2` and so on. A statement can have the same one more than once.
    ///
    /// # Errors
    ///
    /// The statement fails.
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>>;

    /// Runs a statement that gives no rows, once for each list of values. The text has each placeholder once, and in order.
    ///
    /// # Errors
    ///
    /// The statement fails. Some of the lists may have changed records already.
    fn run_many(&mut self, text: &str, values: &[Vec<SqlValue>]) -> Result<()> {
        let mut statement = Statement::new(text);
        for values in values {
            statement.values.clone_from(values);
            self.run(&statement)?;
        }
        Ok(())
    }

    /// Keeps the changes.
    ///
    /// # Errors
    ///
    /// The connection is lost. Then nobody knows if the server has the changes.
    fn commit(&mut self) -> Result<()>;

    /// Takes the changes back.
    ///
    /// # Errors
    ///
    /// The connection is lost. Then the server takes the changes back itself.
    fn rollback(&mut self) -> Result<()>;
}

/// Opens a connection.
pub(crate) type Open = dyn Fn(&Login) -> Result<Box<dyn Connection>> + Send + Sync;
