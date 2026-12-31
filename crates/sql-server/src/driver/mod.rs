//! The way to the server, through `tiberius`.

mod connect;
mod error;
mod value;

use std::time::Duration;

use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql::{Database, Lease, Pool, Row, SqlValue, Statement, Transaction};
use agent_framework_types::Result;
use futures_util::TryStreamExt;
use tiberius::{Query, QueryItem};

pub(crate) use connect::TokenSource;
pub use error::ServerError;

use connect::{Connection, Server};
use error::{Guard, failed};
use value::{parameter, read_row};

/// The most open connections.
const MAX_CONNECTIONS: usize = 10;

/// A database with its open connections.
pub(crate) struct SqlServerDatabase {
    pool: Pool<Server>,
}

impl SqlServerDatabase {
    /// Reads the address. It does not connect.
    pub(crate) fn new(
        address: &Secret,
        token: Option<TokenSource>,
        query_timeout: Option<Duration>,
    ) -> Result<Self> {
        let server = Server::new(address, token, query_timeout)?;
        Ok(Self {
            pool: Pool::new(server, MAX_CONNECTIONS),
        })
    }
}

/// Runs a statement, and gives the rows of all its parts.
async fn run(connection: &mut Connection, text: &str, values: &[SqlValue]) -> Result<Vec<Row>> {
    let mut query = Query::new(Guard::around(text));
    for value in values {
        query.bind(parameter(value)?);
    }
    let mut stream = query.query(connection).await.map_err(failed)?;
    let mut guard = Guard::default();
    let mut rows = Vec::new();
    loop {
        match stream.try_next().await {
            Ok(Some(QueryItem::Row(row))) if guard.takes(&row) => {}
            Ok(Some(QueryItem::Row(row))) => rows.push(read_row(row)?),
            Ok(Some(QueryItem::Metadata(_))) => {}
            Ok(None) => break,
            // The first error is the reason for the later ones.
            Err(error) => return Err(guard.error().unwrap_or_else(|| failed(error))),
        }
    }
    match guard.error() {
        Some(error) => Err(error),
        None => Ok(rows),
    }
}

impl Database for SqlServerDatabase {
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async move {
            let mut lease = self.pool.get().await?;
            // After an error nobody knows how much of the answer is still on its way, so the connection closes then.
            let rows = run(&mut lease, &statement.text, &statement.values).await?;
            lease.give_back();
            Ok(rows)
        })
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        Box::pin(async move {
            let mut lease = self.pool.get().await?;
            lease.begin_transaction().await.map_err(failed)?;
            Ok(Box::new(Open(lease)) as Box<dyn Transaction>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.pool.close() })
    }
}

/// An open transaction. When it is dropped, its connection closes, and the server takes the changes back.
struct Open(Lease<Server>);

impl Transaction for Open {
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(run(&mut self.0, &statement.text, &statement.values))
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            self.0.commit_transaction().await.map_err(failed)?;
            self.0.give_back();
            Ok(())
        })
    }

    /// After some errors the server has taken the changes back already, and a second time is an error. The end of the connection is right
    /// in each case, and an error is rare.
    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            drop(self);
            Ok(())
        })
    }
}
