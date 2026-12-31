//! The one connection of a store, on a thread of its own.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql::{Answer, Blocking, Database, Row, SqlValue, Statement, Transaction};
use agent_framework_types::{Error, ErrorKind, Result};
use tokio::sync::{Mutex as Turn, OwnedMutexGuard};

use crate::connection::{Config, Connection, Open};

/// How to open the connection.
struct Source {
    address: Secret,
    config: Config,
    open: Box<Open>,
}

/// What the thread has.
struct Session {
    source: Source,
    connection: Option<Box<dyn Connection>>,
}

impl Session {
    /// The connection. The first statement opens it.
    fn connect(&mut self) -> Result<&mut Box<dyn Connection>> {
        if self.connection.is_none() {
            // The error of the driver can quote the address and the options, so it does not go on.
            let Source {
                address,
                config,
                open,
            } = &self.source;
            let connection = open(address, config).map_err(|_| {
                Error::new(
                    ErrorKind::Integration,
                    "DuckDB connection failed. Verify the connection string and configuration.",
                )
            })?;
            return Ok(self.connection.insert(connection));
        }
        self.connection.as_mut().ok_or_else(closed)
    }

    /// Runs the same text once for each list of values.
    fn run(&mut self, text: String, values: Vec<Vec<SqlValue>>) -> Result<Vec<Vec<Row>>> {
        let connection = self.connect()?;
        let mut statement = Statement::new(text);
        let runs = values.into_iter().map(|values| {
            statement.values = values;
            connection.run(&statement)
        });
        runs.collect()
    }

    /// Takes back what a transaction has changed.
    fn rollback(&mut self) -> Result<()> {
        // Without a connection nothing has changed, and this is no time to open one.
        self.connection.as_mut().map_or(Ok(()), |connection| {
            connection.run(&Statement::new("ROLLBACK")).map(drop)
        })
    }
}

enum Thread {
    /// Nobody has asked for something yet.
    Idle(Source),
    Running(Blocking<Session>),
    Closed,
}

fn closed() -> Error {
    Error::new(ErrorKind::Integration, "The DuckDB client is closed.")
}

/// Gives a job to the thread. The first job starts it.
fn send<A: Send + 'static>(
    thread: &Mutex<Thread>,
    job: impl FnOnce(&mut Session) -> A + Send + 'static,
) -> Result<Answer<A>> {
    let mut thread = thread.lock().unwrap_or_else(PoisonError::into_inner);
    *thread = match std::mem::replace(&mut *thread, Thread::Closed) {
        Thread::Idle(source) => Thread::Running(Blocking::start("DuckDB", move || Session {
            source,
            connection: None,
        })?),
        other => other,
    };
    match &*thread {
        Thread::Running(running) => running.send(job),
        Thread::Idle(_) | Thread::Closed => Err(closed()),
    }
}

async fn ask(
    thread: &Mutex<Thread>,
    text: &str,
    values: Vec<Vec<SqlValue>>,
) -> Result<Vec<Vec<Row>>> {
    let text = text.to_owned();
    let answer = send(thread, move |session| session.run(text, values))?;
    answer.wait().await?
}

async fn ask_one(thread: &Mutex<Thread>, statement: &Statement) -> Result<Vec<Row>> {
    let answers = ask(thread, &statement.text, vec![statement.values.clone()]).await?;
    Ok(answers.into_iter().flatten().collect())
}

/// One connection that does one thing after the other.
///
/// The thread starts with the first statement, and also the connection opens then. When a caller stops, a statement that has started
/// still comes to its end.
pub(crate) struct Worker {
    thread: Arc<Mutex<Thread>>,
    /// All statements of one transaction must come without another one between them.
    turn: Arc<Turn<()>>,
}

impl Worker {
    pub(crate) fn new(address: Secret, config: Config, open: Box<Open>) -> Self {
        let source = Source {
            address,
            config,
            open,
        };
        Self {
            thread: Arc::new(Mutex::new(Thread::Idle(source))),
            turn: Arc::default(),
        }
    }
}

impl Database for Worker {
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(async move {
            let _turn = self.turn.lock().await;
            ask_one(&self.thread, statement).await
        })
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        Box::pin(async move {
            let mut transaction = OpenTransaction {
                thread: Arc::clone(&self.thread),
                is_open: true,
                _turn: Arc::clone(&self.turn).lock_owned().await,
            };
            let begin = Statement::new("BEGIN TRANSACTION");
            transaction.query(&begin).await?;
            Ok(Box::new(transaction) as Box<dyn Transaction>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            // A transaction of another caller comes to its end first.
            let _turn = self.turn.lock().await;
            let thread = {
                let mut thread = self.thread.lock().unwrap_or_else(PoisonError::into_inner);
                std::mem::replace(&mut *thread, Thread::Closed)
            };
            if let Thread::Running(running) = thread {
                // The file is free for others after this. An error is a thread that has stopped, and then the connection is closed too.
                let _ = running.run(|session| session.connection = None).await;
            }
        })
    }
}

/// The transaction of one caller. The others wait until it is dropped.
struct OpenTransaction {
    thread: Arc<Mutex<Thread>>,
    /// The connection may still have changes that nobody has kept or taken back.
    is_open: bool,
    _turn: OwnedMutexGuard<()>,
}

impl OpenTransaction {
    /// Puts the end behind the work that is still in the queue. The next caller comes after it.
    fn send_rollback(&mut self) -> Result<Answer<Result<()>>> {
        self.is_open = false;
        send(&self.thread, Session::rollback)
    }
}

impl Drop for OpenTransaction {
    fn drop(&mut self) {
        if self.is_open {
            // Without its thread the connection is gone, and its open changes too.
            let _ = self.send_rollback();
        }
    }
}

impl Transaction for OpenTransaction {
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        Box::pin(ask_one(&self.thread, statement))
    }

    fn query_many<'a>(
        &'a mut self,
        text: &'a str,
        values: Vec<Vec<SqlValue>>,
    ) -> BoxFuture<'a, Result<Vec<Vec<Row>>>> {
        Box::pin(ask(&self.thread, text, values))
    }

    fn commit(mut self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move {
            // After an error here the drop takes the changes back.
            self.query(&Statement::new("COMMIT")).await?;
            self.is_open = false;
            Ok(())
        })
    }

    fn rollback(mut self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async move { self.send_rollback()?.wait().await? })
    }
}
