//! The way to the server, through `tokio-postgres`.

mod connect;
mod error;
mod value;

use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql::{Database, Lease, Pool, Row, SqlValue, Statement, Transaction};
use agent_framework_types::Result;
use futures_util::{StreamExt, TryStreamExt, stream};
use rustls::ClientConfig;
use tokio_postgres::{Client, ToStatement};

pub use error::ServerError;

use connect::Server;
use error::failed;
use value::{Cell, Parameter};

/// The most open connections.
const MAX_CONNECTIONS: usize = 10;
/// How many runs of a statement are on their way at the same time.
const PIPELINE: usize = 64;

/// A database with its open connections.
pub(crate) struct PostgresDatabase {
    pool: Pool<Server>,
}

impl PostgresDatabase {
    /// Reads the address. It does not connect.
    pub(crate) fn new(address: &Secret, tls: Option<ClientConfig>) -> Result<Self> {
        let server = Server::new(address, tls)?;
        Ok(Self {
            pool: Pool::new(server, MAX_CONNECTIONS),
        })
    }
}

async fn run<T: ?Sized + ToStatement + Sync>(
    client: &Client,
    text: &T,
    values: &[SqlValue],
) -> Result<Vec<Row>> {
    let rows = client.query_raw(text, values.iter().map(Parameter)).await;
    let rows = rows.map_err(failed)?.map_err(failed);
    let read = |row: tokio_postgres::Row| {
        let cells = (0..row.len()).map(|place| row.try_get::<_, Cell>(place));
        let cells = cells.map(|cell| cell.map(|Cell(value)| value));
        cells.collect::<Result<Row, _>>().map_err(failed)
    };
    rows.and_then(|row| std::future::ready(read(row)))
        .try_collect()
        .await
}

impl Database for PostgresDatabase {
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async move {
            let lease = self.pool.get().await?;
            let result = run(&lease, statement.text.as_str(), &statement.values).await;
            // After an error of the statement the connection is still good. The pool drops one that is closed.
            lease.give_back();
            result
        })
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        Box::pin(async move {
            let lease = self.pool.get().await?;
            lease.batch_execute("BEGIN").await.map_err(failed)?;
            Ok(Box::new(Open(lease)) as Box<dyn Transaction>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.pool.close() })
    }
}

/// An open transaction. When it is dropped, its connection closes, and the server takes the changes back.
struct Open(Lease<Server>);

impl Open {
    async fn end(self, text: &str) -> Result<()> {
        self.0.batch_execute(text).await.map_err(failed)?;
        self.0.give_back();
        Ok(())
    }
}

impl Transaction for Open {
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(run(&self.0, statement.text.as_str(), &statement.values))
    }

    /// Sends the values without a wait for each answer. The server runs them in this order.
    fn query_many<'a>(
        &'a mut self,
        text: &'a str,
        values: Vec<Vec<SqlValue>>,
    ) -> BoxFuture<'a, Result<Vec<Vec<Row>>>> {
        Box::pin(async move {
            let client: &Client = &self.0;
            let statement = &client.prepare(text).await.map_err(failed)?;
            let runs = stream::iter(values);
            let runs = runs.map(|values| async move { run(client, statement, &values).await });
            runs.buffered(PIPELINE).try_collect().await
        })
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(self.end("COMMIT"))
    }

    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(self.end("ROLLBACK"))
    }
}
