//! Work of two callers on the one connection, and callers that stop.

use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use agent_framework_core::Environment;
use agent_framework_duckdb::{Connection, DuckDbStore};
use agent_framework_sql::{Row, Statement, driver_error};
use agent_framework_types::Result;
use agent_framework_vectors::{Collection, Definition, Field, FieldType};
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<String>>>;

/// Keeps the first word of each statement. An insert says when it starts, and can wait or fail.
struct Recorder {
    log: Log,
    inserts: mpsc::Sender<()>,
    fails_at: Option<&'static str>,
}

impl Connection for Recorder {
    fn run(&mut self, statement: &Statement) -> Result<Vec<Row>> {
        let word = statement.text.split(' ').next().unwrap().to_owned();
        self.log.lock().unwrap().push(word.clone());
        if word == "INSERT" {
            let _ = self.inserts.send(());
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.fails_at == Some(word.as_str()) {
            return Err(driver_error("DuckDB", "no"));
        }
        assert_ne!(word, "PANIC");
        Ok(Vec::new())
    }
}

struct Fixture {
    rows: Collection<Value>,
    store: DuckDbStore,
    log: Log,
    inserts: mpsc::Receiver<()>,
}

impl Fixture {
    fn new(fails_at: Option<&'static str>) -> Self {
        let (log, (sender, inserts)) = (Log::default(), mpsc::channel());
        let kept = Arc::clone(&log);
        let builder = DuckDbStore::builder().environment(Environment::empty());
        let store = builder.opener(move |_, _| {
            Ok(Box::new(Recorder {
                log: Arc::clone(&kept),
                inserts: sender.clone(),
                fails_at,
            }))
        });
        let store = store.build().unwrap();
        let fields = [
            Field::key("id", FieldType::Text),
            Field::data("text", FieldType::Text),
        ];
        let definition = Definition::new(fields).unwrap();
        let rows = Collection::open(&store, "rows", definition).unwrap();
        Self {
            rows,
            store,
            log,
            inserts,
        }
    }

    fn words(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

fn records(count: usize) -> Vec<Value> {
    let ids = 0..count;
    ids.map(|id| json!({"id": id.to_string(), "text": "a"}))
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transaction_has_the_connection_for_itself() {
    let fixture = Fixture::new(None);
    let records = records(2);
    let (one, two, read) = tokio::join!(
        fixture.rows.upsert(&records),
        fixture.rows.upsert(&records),
        fixture.rows.get(["0"]),
    );
    let answers = (one.unwrap(), two.unwrap(), read.unwrap());
    assert_eq!(answers.2, Vec::<Value>::new());
    let words = fixture.words().join(" ");
    let write = "BEGIN INSERT INSERT COMMIT";
    assert_eq!(words.matches(write).count(), 2, "{words}");
    let rest = words.replace(write, "");
    assert_eq!(rest.trim(), "SELECT", "{words}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_that_stops_leaves_no_change() {
    let fixture = Fixture::new(None);
    let writer = tokio::spawn({
        let rows = fixture.rows.clone();
        async move { rows.upsert(&records(3)).await }
    });
    let inserts = fixture.inserts;
    let wait = move || inserts.recv_timeout(Duration::from_secs(5));
    tokio::task::spawn_blocking(wait).await.unwrap().unwrap();
    writer.abort();
    assert!(writer.await.unwrap_err().is_cancelled());
    fixture.rows.get(["0"]).await.unwrap();
    let words = fixture.log.lock().unwrap().clone();
    let expected = ["BEGIN", "INSERT", "INSERT", "INSERT", "ROLLBACK", "SELECT"];
    assert_eq!(words, expected);
}

#[tokio::test]
async fn an_error_takes_the_changes_back() {
    for (word, expected) in [
        ("INSERT", "BEGIN INSERT ROLLBACK SELECT"),
        ("COMMIT", "BEGIN INSERT INSERT COMMIT ROLLBACK SELECT"),
    ] {
        let fixture = Fixture::new(Some(word));
        fixture.rows.upsert(&records(2)).await.unwrap_err();
        fixture.rows.get(["0"]).await.unwrap();
        assert_eq!(fixture.words().join(" "), expected);
    }
}

#[tokio::test]
async fn a_connection_that_does_not_open_is_tried_again() {
    let count = Arc::new(Mutex::new(0));
    let calls = Arc::clone(&count);
    let builder = DuckDbStore::builder().environment(Environment::empty());
    let store = builder.opener(move |_, _| {
        *calls.lock().unwrap() += 1;
        Err("no".into())
    });
    let store = store.build().unwrap();
    let definition = Definition::new([Field::key("id", FieldType::Text)]).unwrap();
    let rows = Collection::<Value>::open(&store, "rows", definition).unwrap();
    // The end of a transaction does not open a connection.
    rows.upsert(&[json!({"id": "a"})]).await.unwrap_err();
    assert_eq!(*count.lock().unwrap(), 1);
    rows.exists().await.unwrap_err();
    assert_eq!(*count.lock().unwrap(), 2);
}

/// Some drivers panic for a type that they do not know. The caller must get an error and never wait forever.
#[tokio::test]
async fn a_driver_that_panics_is_an_error() {
    let builder = DuckDbStore::builder().environment(Environment::empty());
    let store = builder.opener(|_, _| panic!("the driver has a mistake"));
    let store = store.build().unwrap();
    let definition = Definition::new([Field::key("id", FieldType::Text)]).unwrap();
    let rows = Collection::<Value>::open(&store, "rows", definition).unwrap();
    for _ in 0..2 {
        let error = tokio::time::timeout(Duration::from_secs(5), rows.exists()).await;
        assert!(error.unwrap().is_err());
    }
    let close = tokio::time::timeout(Duration::from_secs(5), store.close());
    close.await.unwrap();
}

/// The connection also closes without a call.
#[tokio::test]
async fn the_last_store_that_goes_away_closes_the_connection() {
    let fixture = Fixture::new(None);
    fixture.rows.exists().await.unwrap();
    let Fixture {
        rows,
        store,
        inserts,
        ..
    } = fixture;
    drop((rows, store));
    let wait = move || inserts.recv_timeout(Duration::from_secs(5));
    let end = tokio::task::spawn_blocking(wait).await.unwrap();
    assert_eq!(end, Err(mpsc::RecvTimeoutError::Disconnected));
}
