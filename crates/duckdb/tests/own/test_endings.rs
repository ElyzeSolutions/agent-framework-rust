//! Callers that stop, a rollback that fails, and the end of a store.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_duckdb::{Connection, DuckDbStore};
use agent_framework_sql::{Row, Statement, driver_error};
use agent_framework_types::Result;
use agent_framework_vectors::{Collection, Definition, Field, FieldType};
use serde_json::{Value, json};

/// What the test and the connections know together.
#[derive(Default)]
struct Shared {
    words: Mutex<Vec<String>>,
    opened: AtomicUsize,
    closed: AtomicUsize,
    /// This statement waits for the gate.
    slow: Mutex<Option<&'static str>>,
    /// These statements fail.
    broken: Mutex<Vec<&'static str>>,
}

struct Gated {
    shared: Arc<Shared>,
    started: mpsc::Sender<()>,
    gate: Arc<Mutex<mpsc::Receiver<()>>>,
}

impl Connection for Gated {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        let word = statement.text.split(' ').next().unwrap();
        self.shared.words.lock().unwrap().push(word.to_owned());
        let is_slow = self
            .shared
            .slow
            .lock()
            .unwrap()
            .take_if(|slow| *slow == word);
        if is_slow.is_some() {
            let _ = self.started.send(());
            let gate = self.gate.lock().unwrap();
            gate.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        if self.shared.broken.lock().unwrap().contains(&word) {
            return Err(driver_error("DuckDB", "no"));
        }
        Ok(Vec::new())
    }
}

impl Drop for Gated {
    fn drop(&mut self) {
        self.shared.closed.fetch_add(1, Ordering::SeqCst);
    }
}

struct Fixture {
    rows: Collection<Value>,
    store: DuckDbStore,
    shared: Arc<Shared>,
    started: mpsc::Receiver<()>,
    gate: mpsc::Sender<()>,
}

impl Fixture {
    fn new(address: &str) -> Self {
        let shared = Arc::<Shared>::default();
        let (sender, started) = mpsc::channel();
        let (gate, receiver) = mpsc::channel();
        let (kept, receiver) = (Arc::clone(&shared), Arc::new(Mutex::new(receiver)));
        let builder = DuckDbStore::builder().environment(Environment::empty());
        let builder = builder.connection_string(address);
        let store = builder.opener(move |_, _| {
            kept.opened.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(Gated {
                shared: Arc::clone(&kept),
                started: sender.clone(),
                gate: Arc::clone(&receiver),
            }))
        });
        let store = store.build().unwrap();
        let fields = [
            Field::key("id", FieldType::Text),
            Field::data("text", FieldType::Text),
        ];
        let rows = Collection::open(&store, "rows", Definition::new(fields).unwrap());
        Self {
            rows: rows.unwrap(),
            store,
            shared,
            started,
            gate,
        }
    }

    fn hold(&self, word: &'static str) {
        *self.shared.slow.lock().unwrap() = Some(word);
    }

    /// Waits until the held statement runs.
    fn wait(&self) {
        self.started.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    fn words(&self) -> String {
        self.shared.words.lock().unwrap().join(" ")
    }
}

fn record() -> [Value; 1] {
    [json!({"id": "a", "text": "a"})]
}

#[tokio::test(flavor = "multi_thread")]
async fn a_delete_that_nobody_waits_for_removes_nothing() {
    let fixture = Fixture::new("file");
    fixture.hold("DELETE");
    let rows = fixture.rows.clone();
    let delete = tokio::spawn(async move { rows.delete(["a"]).await });
    fixture.wait();
    delete.abort();
    assert!(delete.await.unwrap_err().is_cancelled());
    fixture.gate.send(()).unwrap();
    fixture.rows.get(["a"]).await.unwrap();
    assert_eq!(fixture.words(), "BEGIN DELETE ROLLBACK SELECT");
}

/// Nobody knows what the open transaction still holds, so nobody uses the connection again.
#[tokio::test]
async fn a_rollback_that_fails_ends_the_connection() {
    for (address, is_lost) in [("file", false), (":memory:", true)] {
        let fixture = Fixture::new(address);
        // A new transaction cannot start in the open one.
        *fixture.shared.broken.lock().unwrap() = vec!["INSERT", "ROLLBACK"];
        fixture.rows.upsert(&record()).await.unwrap_err();
        let end = fixture.rows.get(["a"]).await;
        assert_eq!(fixture.shared.closed.load(Ordering::SeqCst), 1, "{address}");
        // A new connection to a memory would be an empty database.
        assert_eq!(end.is_err(), is_lost, "{address}");
        let opened = fixture.shared.opened.load(Ordering::SeqCst);
        assert_eq!(opened, if is_lost { 1 } else { 2 }, "{address}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn callers_that_left_do_not_fill_the_queue() {
    let fixture = Fixture::new("file");
    fixture.hold("SELECT");
    let limit = Duration::from_millis(20);
    for _ in 0..5 {
        let read = fixture.rows.get(["a"]);
        tokio::time::timeout(limit, read).await.unwrap_err();
    }
    fixture.wait();
    fixture.gate.send(()).unwrap();
    fixture.rows.upsert(&record()).await.unwrap();
    assert_eq!(fixture.words(), "SELECT BEGIN INSERT COMMIT");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_close_ends_what_the_first_one_began() {
    let fixture = Fixture::new("file");
    fixture.hold("INSERT");
    let rows = fixture.rows.clone();
    let write = tokio::spawn(async move { rows.upsert(&record()).await });
    fixture.wait();
    let limit = Duration::from_millis(20);
    for _ in 0..2 {
        let close = fixture.store.close();
        tokio::time::timeout(limit, close).await.unwrap_err();
    }
    // Nothing new begins, and the write comes to its end.
    fixture.rows.get(["a"]).await.unwrap_err();
    fixture.gate.send(()).unwrap();
    write.await.unwrap().unwrap();
    fixture.store.close().await;
    assert_eq!(fixture.shared.closed.load(Ordering::SeqCst), 1);
    assert_eq!(fixture.words(), "BEGIN INSERT COMMIT");
    fixture.store.close().await;
}
