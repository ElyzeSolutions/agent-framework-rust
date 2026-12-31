//! What a connection does when callers stop, meet each other or lose the server.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_oracle::{
    AccessToken, Connection, OracleError, OracleStore, OracleStoreBuilder,
};
use agent_framework_sql::{Row, SqlValue, Statement, driver_error};
use agent_framework_types::{Error, ErrorKind, Result};
use agent_framework_vectors::{Collection, Definition, Field, FieldType, UpsertOptions};
use serde_json::{Value, json};
use tokio::time::timeout;

const LIMIT: Duration = Duration::from_secs(5);

type Answer = Box<dyn FnOnce() -> Result<()> + Send>;

/// The server of a test. It keeps the first word of each statement, and a test says what the next writes give.
#[derive(Clone, Default)]
struct Server {
    words: Arc<Mutex<Vec<String>>>,
    sizes: Arc<Mutex<Vec<usize>>>,
    writes: Arc<Mutex<VecDeque<Answer>>>,
    fails_to_commit: Arc<Mutex<bool>>,
    opened: Arc<AtomicUsize>,
}

struct Session(Server);

impl Drop for Session {
    fn drop(&mut self) {
        self.0.add("close");
    }
}

impl Server {
    fn add(&self, word: &str) {
        self.words.lock().unwrap().push(word.to_owned());
    }

    /// The words until now, and an empty list for later.
    fn take(&self) -> String {
        std::mem::take(&mut *self.words.lock().unwrap()).join(" ")
    }

    fn next_writes(&self, answers: impl IntoIterator<Item = Answer>) {
        self.writes.lock().unwrap().extend(answers);
    }

    fn builder(&self) -> OracleStoreBuilder {
        let server = self.clone();
        let builder = OracleStore::builder().environment(Environment::empty());
        builder.opener(move |_| {
            server.opened.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Session(server.clone())))
        })
    }

    fn open(&self) -> Collection<Value> {
        open(&self.builder().build().unwrap())
    }

    /// Waits until the threads have written this word.
    async fn wait_for(&self, word: &str) {
        let wait = async {
            while !self.words.lock().unwrap().iter().any(|one| one == word) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        timeout(LIMIT, wait).await.unwrap();
    }
}

impl Connection for Session {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        self.0.add(statement.text.split(' ').next().unwrap());
        Ok(Vec::new())
    }

    fn run_many(&mut self, _: &str, values: &[Vec<SqlValue>]) -> Result<()> {
        self.0.add("MERGE");
        self.0.sizes.lock().unwrap().push(values.len());
        let answer = self.0.writes.lock().unwrap().pop_front();
        answer.map_or(Ok(()), |answer| answer())
    }

    fn commit(&mut self) -> Result<()> {
        self.0.add("commit");
        if *self.0.fails_to_commit.lock().unwrap() {
            return Err(driver_error("Oracle", "the connection is lost"));
        }
        Ok(())
    }

    fn rollback(&mut self) -> Result<()> {
        self.0.add("rollback");
        Ok(())
    }
}

fn open(store: &OracleStore) -> Collection<Value> {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::vector("vector", 2),
    ];
    Collection::open(store, "NOTES", Definition::new(fields).unwrap()).unwrap()
}

fn records(count: usize) -> Vec<Value> {
    let ids = 0..count;
    ids.map(|id| json!({"id": id.to_string(), "vector": [1, 0]}))
        .collect()
}

async fn write(notes: &Collection<Value>, count: usize) -> Result<()> {
    let options = UpsertOptions::keep_vectors();
    notes.upsert_with(&records(count), &options).await.map(drop)
}

/// The error of the server when a key is there already.
fn duplicate() -> Error {
    driver_error("Oracle", OracleError::new(1))
}

fn fails(error: fn() -> Error) -> Answer {
    Box::new(move || Err(error()))
}

fn no() -> Error {
    driver_error("Oracle", "no")
}

/// Two callers can make the same new record at the same time, and then the second one gets an error for a key that is there.
#[tokio::test]
async fn a_write_that_meets_a_new_twin_starts_again() {
    let server = Server::default();
    let notes = server.open();
    server.next_writes([fails(duplicate), fails(duplicate)]);
    write(&notes, 1).await.unwrap();
    assert_eq!(server.take(), "ALTER MERGE MERGE MERGE commit");
    server.next_writes([fails(duplicate), fails(duplicate), fails(duplicate)]);
    let error = write(&notes, 1).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(format!("{error:?}").contains("code: Some(1)"), "{error:?}");
    assert_eq!(server.take(), "MERGE MERGE MERGE rollback");
}

#[tokio::test]
async fn another_error_takes_the_changes_back_at_once() {
    let server = Server::default();
    let notes = server.open();
    server.next_writes([fails(no)]);
    write(&notes, 1).await.unwrap_err();
    assert_eq!(server.take(), "ALTER MERGE rollback");
}

#[tokio::test]
async fn a_big_write_goes_in_parts_and_is_kept_once() {
    let server = Server::default();
    // It lives until the end of the test, so that its end is not in the words.
    let notes = server.open();
    write(&notes, 1201).await.unwrap();
    assert_eq!(server.take(), "ALTER MERGE MERGE MERGE commit");
    assert_eq!(*server.sizes.lock().unwrap(), [500, 500, 201]);
}

/// The server keeps the changes of a connection that ends in the normal way.
#[tokio::test(flavor = "multi_thread")]
async fn a_caller_that_stops_leaves_no_change() {
    let server = Server::default();
    let notes = server.open();
    let (go, wait) = mpsc::channel::<()>();
    let slow: Answer = Box::new(move || {
        wait.recv_timeout(LIMIT).unwrap();
        Ok(())
    });
    server.next_writes([slow]);
    let writer = tokio::spawn({
        let notes = notes.clone();
        async move { write(&notes, 1).await }
    });
    server.wait_for("MERGE").await;
    writer.abort();
    assert!(writer.await.unwrap_err().is_cancelled());
    go.send(()).unwrap();
    server.wait_for("close").await;
    assert_eq!(server.take(), "ALTER MERGE rollback close");
    // The next caller has a new connection.
    notes.get(["0"]).await.unwrap();
    assert_eq!(server.take(), "ALTER SELECT");
}

/// Nobody knows if the server has the changes, so the store says so and does not use the connection again.
#[tokio::test(flavor = "multi_thread")]
async fn a_lost_commit_is_an_error_and_ends_the_connection() {
    let server = Server::default();
    let notes = server.open();
    *server.fails_to_commit.lock().unwrap() = true;
    let error = write(&notes, 1).await.unwrap_err();
    assert!(format!("{error:?}").contains("is lost"), "{error:?}");
    server.wait_for("close").await;
    assert_eq!(server.take(), "ALTER MERGE commit rollback close");
}

/// A read changes nothing. A table statement keeps its change itself, and a delete does not.
#[tokio::test]
async fn only_a_statement_with_a_change_needs_a_commit() {
    let server = Server::default();
    let notes = server.open();
    notes.get(["0"]).await.unwrap();
    assert_eq!(server.take(), "ALTER SELECT");
    notes.delete(["0"]).await.unwrap();
    assert_eq!(server.take(), "DELETE commit");
    assert_eq!(server.opened.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn there_are_never_more_connections_than_the_limit() {
    let server = Server::default();
    let store = server.builder().max_connections(2).build().unwrap();
    let notes = open(&store);
    let nap = || -> Answer {
        Box::new(|| {
            std::thread::sleep(Duration::from_millis(20));
            Ok(())
        })
    };
    server.next_writes((0..8).map(|_| nap()));
    let writers = (0..8).map(|_| {
        let notes = notes.clone();
        tokio::spawn(async move { write(&notes, 1).await })
    });
    for writer in writers.collect::<Vec<_>>() {
        timeout(LIMIT, writer).await.unwrap().unwrap().unwrap();
    }
    assert_eq!(server.opened.load(Ordering::SeqCst), 2);
    store.close().await;
    server.wait_for("close").await;
}

/// The caller must get an error and never wait forever.
#[tokio::test]
async fn a_driver_that_panics_is_an_error() {
    let builder = OracleStore::builder().environment(Environment::empty());
    let store = builder.opener(|_| panic!("the driver has a mistake"));
    let notes = open(&store.build().unwrap());
    for _ in 0..2 {
        let error = timeout(LIMIT, notes.exists()).await.unwrap();
        assert_eq!(error.unwrap_err().kind(), ErrorKind::Integration);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn each_new_connection_asks_for_a_token() {
    let server = Server::default();
    let count = Arc::new(AtomicUsize::new(0));
    let calls = Arc::clone(&count);
    let store = server.builder().access_token(move || {
        let call = calls.fetch_add(1, Ordering::SeqCst);
        let token = if call == 1 {
            Err(Error::new(ErrorKind::Integration, "no token"))
        } else {
            Ok(AccessToken::new("token"))
        };
        Box::pin(std::future::ready(token))
    });
    let notes = open(&store.build().unwrap());
    notes.exists().await.unwrap();
    notes.exists().await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    server.next_writes([fails(no)]);
    *server.fails_to_commit.lock().unwrap() = true;
    notes.delete(["0"]).await.unwrap_err();
    let error = notes.exists().await.unwrap_err();
    assert!(error.to_string().contains("no token"), "{error}");
    notes.exists().await.unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 3);
}
