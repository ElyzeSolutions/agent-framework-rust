//! A connection that blocks, on a thread of its own.

use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;

use agent_framework_core::{BoxFuture, Secret};
use agent_framework_sql::{Database, Row, SqlValue, Statement, Transaction, driver_error};
use agent_framework_types::{Error, ErrorKind, Result};
use tokio::sync::{Mutex as Turn, OwnedMutexGuard, oneshot};

use crate::connection::{Config, Connection, Open};

const NAME: &str = "DuckDB";

/// How to open the connection.
struct Source {
    address: Secret,
    config: Config,
    open: Box<Open>,
}

impl Source {
    fn connect(&self) -> Result<Box<dyn Connection>> {
        // The error of the driver can quote the address and the options, so it does not go on.
        (self.open)(&self.address, &self.config).map_err(|_| {
            Error::new(
                ErrorKind::Integration,
                "DuckDB connection failed. Verify the connection string and configuration.",
            )
        })
    }
}

/// Work for the thread.
enum Job {
    /// The same text, once for each list of values.
    Run {
        text: String,
        values: Vec<Vec<SqlValue>>,
        answer: oneshot::Sender<Result<Vec<Vec<Row>>>>,
    },
    /// Takes back what a transaction has changed.
    Rollback(oneshot::Sender<Result<()>>),
    /// The last job.
    Close(oneshot::Sender<()>),
}

enum Thread {
    /// Nobody has asked for something yet.
    Idle(Source),
    Running(mpsc::Sender<Job>),
    Closed,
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

fn stopped() -> Error {
    driver_error(NAME, "The thread of the connection has stopped.")
}

fn send(thread: &Mutex<Thread>, job: Job) -> Result<()> {
    let mut thread = thread.lock().unwrap_or_else(PoisonError::into_inner);
    if let Thread::Idle(_) = *thread {
        let (sender, jobs) = mpsc::channel();
        if let Thread::Idle(source) = std::mem::replace(&mut *thread, Thread::Running(sender)) {
            let builder = thread::Builder::new().name("agent-framework-duckdb".to_owned());
            // The thread ends by itself after the last job.
            builder
                .spawn(move || work(&source, &jobs))
                .map(drop)
                .map_err(|error| driver_error(NAME, error))?;
        }
    }
    match &*thread {
        Thread::Running(jobs) => jobs.send(job).map_err(|_| stopped()),
        Thread::Idle(_) | Thread::Closed => Err(Error::new(
            ErrorKind::Integration,
            "The DuckDB client is closed.",
        )),
    }
}

/// The loop of the thread. It ends when the store closes, or when nobody can send a job any more.
fn work(source: &Source, jobs: &mpsc::Receiver<Job>) {
    let mut connection: Option<Box<dyn Connection>> = None;
    for job in jobs {
        match job {
            Job::Run {
                text,
                values,
                answer,
            } => {
                let result = run(source, &mut connection, text, values);
                // The caller can be gone. That is no error.
                let _ = answer.send(result);
            }
            Job::Rollback(answer) => {
                // Without a connection nothing has changed, and this is no time to open one.
                let result = connection.as_mut().map_or(Ok(()), |connection| {
                    connection.run(&Statement::new("ROLLBACK")).map(drop)
                });
                let _ = answer.send(result);
            }
            Job::Close(answer) => {
                drop(connection);
                let _ = answer.send(());
                return;
            }
        }
    }
}

fn run(
    source: &Source,
    connection: &mut Option<Box<dyn Connection>>,
    text: String,
    values: Vec<Vec<SqlValue>>,
) -> Result<Vec<Vec<Row>>> {
    let connection = match connection {
        Some(connection) => connection,
        None => connection.insert(source.connect()?),
    };
    let mut statement = Statement::new(text);
    let runs = values.into_iter().map(|values| {
        statement.values = values;
        connection.run(&statement)
    });
    runs.collect()
}

async fn ask(
    thread: &Mutex<Thread>,
    text: &str,
    values: Vec<Vec<SqlValue>>,
) -> Result<Vec<Vec<Row>>> {
    let (answer, result) = oneshot::channel();
    let text = text.to_owned();
    send(
        thread,
        Job::Run {
            text,
            values,
            answer,
        },
    )?;
    result.await.map_err(|_| stopped())?
}

async fn ask_one(thread: &Mutex<Thread>, statement: &Statement) -> Result<Vec<Row>> {
    let answers = ask(thread, &statement.text, vec![statement.values.clone()]).await?;
    Ok(answers.into_iter().flatten().collect())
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
            if let Thread::Running(jobs) = thread {
                let (answer, closed) = oneshot::channel();
                if jobs.send(Job::Close(answer)).is_ok() {
                    // An error here is a thread that has stopped. Then the connection is closed too.
                    let _ = closed.await;
                }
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
    fn send_rollback(&mut self) -> Result<oneshot::Receiver<Result<()>>> {
        self.is_open = false;
        let (answer, result) = oneshot::channel();
        send(&self.thread, Job::Rollback(answer))?;
        Ok(result)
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
        Box::pin(async move {
            let result = self.send_rollback()?;
            result.await.map_err(|_| stopped())?
        })
    }
}
