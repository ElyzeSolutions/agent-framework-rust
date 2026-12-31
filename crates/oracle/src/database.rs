//! Connections that block, behind a pool that does not.

use std::error::Error as _;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_sql::{
    Blocking, Connector, Database, Lease, Pool, Row, SqlValue, Statement, Transaction, driver_error,
};
use agent_framework_types::{Error, Result};
use tokio::time::timeout;

use crate::connection::{Connection, Open};
use crate::driver::OracleError;
use crate::login::{Login, TokenSource};

const NAME: &str = "Oracle";
/// The most records of one message to the server, as in Python.
const BATCH: usize = 500;
/// How often a write starts again when another caller makes the same new record at the same time.
const ATTEMPTS: usize = 3;
/// The number of the error for a key that is there already.
const DUPLICATE: u32 = 1;
/// A connection that somebody used in this time is alive.
const FRESH: Duration = Duration::from_secs(10);
const PING: Duration = Duration::from_secs(5);
/// A database can compare texts without a look at upper case. Then a write would replace the record with the key `a` by the one with `A`.
const EXACT_TEXTS: &str = "ALTER SESSION SET NLS_COMP = BINARY NLS_SORT = BINARY";

/// An open connection on its thread.
pub(crate) struct Session {
    connection: Box<dyn Connection>,
    /// There can be changes that nobody has kept or taken back.
    is_changed: bool,
}

impl Session {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        if !statement.text.starts_with("SELECT") {
            self.is_changed = true;
        }
        self.connection.run(statement)
    }

    /// Two callers can make the same new record at the same time. The second one waits for the first one, and then it gets an error. The
    /// record is there now, so the next attempt replaces it.
    fn write(&mut self, text: &str, values: &[Vec<SqlValue>]) -> Result<()> {
        self.is_changed = true;
        for values in values.chunks(BATCH) {
            let mut attempt = 1;
            while let Err(error) = self.connection.run_many(text, values) {
                if attempt == ATTEMPTS || !is_duplicate(&error) {
                    return Err(error);
                }
                attempt += 1;
            }
        }
        Ok(())
    }

    fn keep(&mut self) -> Result<()> {
        if self.is_changed {
            self.connection.commit()?;
            self.is_changed = false;
        }
        Ok(())
    }

    fn take_back(&mut self) -> Result<()> {
        if self.is_changed {
            self.connection.rollback()?;
            self.is_changed = false;
        }
        Ok(())
    }
}

impl Drop for Session {
    /// The server keeps open changes when a session ends in the normal way, so it is not enough to close the connection.
    fn drop(&mut self) {
        // After an error here the connection is lost, and the server takes the changes back.
        let _ = self.take_back();
    }
}

fn is_duplicate(error: &Error) -> bool {
    let source = error.source();
    let source = source.and_then(|source| source.downcast_ref::<OracleError>());
    source.is_some_and(|error| error.code == Some(DUPLICATE))
}

/// The thread of one connection. It is empty until the connection is open.
pub(crate) type Thread = Blocking<Option<Session>>;

/// Does something with the open connection.
async fn with<A: Send + 'static>(
    thread: &Thread,
    job: impl FnOnce(&mut Session) -> Result<A> + Send + 'static,
) -> Result<A> {
    let job = |session: &mut Option<Session>| match session {
        Some(session) => job(session),
        None => Err(driver_error(NAME, "The connection is not open.")),
    };
    thread.run(job).await?
}

/// Opens connections.
pub(crate) struct Server {
    login: Login,
    token: Option<Box<TokenSource>>,
    open: Arc<Open>,
}

impl Server {
    pub(crate) fn new(login: Login, token: Option<Box<TokenSource>>, open: Box<Open>) -> Self {
        Self {
            login,
            token,
            open: Arc::from(open),
        }
    }
}

impl Connector for Server {
    type Connection = Thread;

    fn connect(&self) -> BoxFuture<'_, Result<Thread>> {
        Box::pin(async move {
            let mut login = self.login.clone();
            if let Some(token) = &self.token {
                login.access_token = Some(token().await?);
            }
            let open = Arc::clone(&self.open);
            let thread = Thread::start(NAME, || None)?;
            let connect = move |session: &mut Option<Session>| -> Result<()> {
                let mut connection = open(&login)?;
                connection.run(&Statement::new(EXACT_TEXTS))?;
                *session = Some(Session {
                    connection,
                    is_changed: false,
                });
                Ok(())
            };
            thread.run(connect).await??;
            Ok(thread)
        })
    }

    /// The driver sees a closed connection only when it uses it.
    fn is_alive<'a>(&'a self, thread: &'a mut Thread, idle: Duration) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            if idle < FRESH {
                return true;
            }
            let ping = with(thread, |session| {
                session.run(&Statement::new("SELECT 1 FROM DUAL"))
            });
            matches!(timeout(PING, ping).await, Ok(Ok(_)))
        })
    }
}

/// A database with its open connections.
pub(crate) struct OracleDatabase {
    pool: Pool<Server>,
}

impl OracleDatabase {
    pub(crate) fn new(server: Server, max_connections: usize) -> Self {
        Self {
            pool: Pool::new(server, max_connections),
        }
    }
}

impl Database for OracleDatabase {
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async move {
            let lease = self.pool.get().await?;
            let statement = statement.clone();
            // After an error the connection closes, because it can be the reason.
            let rows = with(&lease, move |session| {
                let rows = session.run(&statement)?;
                session.keep()?;
                Ok(rows)
            });
            let rows = rows.await?;
            lease.give_back();
            Ok(rows)
        })
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        Box::pin(async move {
            // The server starts a transaction with the first change.
            let lease = self.pool.get().await?;
            Ok(Box::new(OpenTransaction(lease)) as Box<dyn Transaction>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move { self.pool.close() })
    }
}

/// An open transaction. When it is dropped, the thread first ends the statement that runs, then takes the changes back and closes the
/// connection.
struct OpenTransaction(Lease<Server>);

impl Transaction for OpenTransaction {
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        let statement = statement.clone();
        Box::pin(with(&self.0, move |session| session.run(&statement)))
    }

    /// Only the writes of records come here, and they give no rows.
    fn query_many<'a>(
        &'a mut self,
        text: &'a str,
        values: Vec<Vec<SqlValue>>,
    ) -> BoxFuture<'a, Result<Vec<Vec<Row>>>> {
        let text = text.to_owned();
        Box::pin(with(&self.0, move |session| {
            session.write(&text, &values)?;
            Ok(vec![Vec::new(); values.len()])
        }))
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            with(&self.0, Session::keep).await?;
            self.0.give_back();
            Ok(())
        })
    }

    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            with(&self.0, Session::take_back).await?;
            self.0.give_back();
            Ok(())
        })
    }
}
