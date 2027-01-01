//! The way of a store to its database.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_types::{Error, ErrorKind, Result};

use crate::database::{Database, Transaction};
use crate::statement::Statement;
use crate::value::Row;

/// The database of a store and of all its collections.
pub(crate) struct Client {
    pub(crate) name: &'static str,
    database: Arc<dyn Database>,
    /// The program gave the database, so it closes it too.
    borrowed: bool,
    closed: AtomicBool,
    /// The end of the database is complete.
    ended: AtomicBool,
}

impl Client {
    pub(crate) fn new(name: &'static str, database: Arc<dyn Database>, borrowed: bool) -> Self {
        Self {
            name,
            database,
            borrowed,
            closed: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        }
    }

    pub(crate) fn check_open(&self) -> Result<()> {
        if self.closed.load(Ordering::Acquire) {
            let text = format!("The {} client is closed.", self.name);
            return Err(Error::new(ErrorKind::Integration, text));
        }
        Ok(())
    }

    /// One statement on its own.
    pub(crate) async fn query(&self, statement: &Statement) -> Result<Vec<Row>> {
        self.check_open()?;
        self.database.query(statement).await
    }

    pub(crate) async fn begin(&self) -> Result<Box<dyn Transaction>> {
        self.check_open()?;
        self.database.begin().await
    }

    /// Keeps the changes when all went well, and takes them back when not.
    pub(crate) async fn finish<T>(
        &self,
        transaction: Box<dyn Transaction>,
        result: Result<T>,
    ) -> Result<T> {
        match result {
            Ok(value) => transaction.commit().await.map(|()| value),
            Err(error) => {
                // The caller needs the first error. The server takes the changes back when the connection ends.
                if transaction.rollback().await.is_err() {
                    tracing::warn!(
                        store = self.name,
                        "The rollback failed too, after another error."
                    );
                }
                Err(error)
            }
        }
    }

    pub(crate) async fn close(&self) {
        self.closed.store(true, Ordering::Release);
        // A caller can stop waiting before the end. Then the next close goes on with it.
        if !self.borrowed && !self.ended.load(Ordering::Acquire) {
            self.database.close().await;
            self.ended.store(true, Ordering::Release);
        }
    }
}
