use std::sync::Arc;

use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_sql::{SqlStore, SqlValue, Statement, driver_error};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Collection, Key, UpsertOptions};
use futures_util::FutureExt;
use serde_json::{Value, json};

use crate::plain::{Plain, definition, notes, store};

fn note(id: impl Into<Value>) -> Value {
    json!({
        "id": id.into(), "text": "a", "size": 1, "part": 0.5, "ready": true,
        "tags": ["x"], "days": [], "vector": [1.0, 0.0],
    })
}

/// A database that gives back the key of an upsert, and 100, 101, … for new records.
fn keys() -> FakeDatabase {
    let next = std::sync::atomic::AtomicI64::new(100);
    FakeDatabase::new(move |statement| {
        let made = || next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(vec![vec![match statement.values.as_slice() {
            [SqlValue::Integer(key), ..] if statement.text.contains("ON CONFLICT") => {
                SqlValue::Integer(*key)
            }
            _ => SqlValue::Integer(made()),
        }]])
    })
}

#[tokio::test]
async fn keys_come_back_in_the_order_of_the_records() {
    let database = keys();
    let records = [note(Value::Null), note(7), note(Value::Null)];
    let options = UpsertOptions::keep_vectors();
    let keys = notes(&database).upsert_with(&records, &options).await;
    assert_eq!(keys.unwrap(), [100, 7, 101].map(Key::Integer));
    let events = database.events();
    assert_eq!(events.first(), Some(&Event::Begin));
    assert_eq!(events.last(), Some(&Event::Commit));
    assert_eq!(events.len(), 5);
}

/// Two callers that lock the same records in another order would wait for each other.
#[tokio::test]
async fn records_are_locked_in_the_order_of_their_keys() {
    let database = keys();
    let records = [note(3), note(1), note(2)];
    let options = UpsertOptions::keep_vectors();
    let keys = notes(&database).upsert_with(&records, &options).await;
    assert_eq!(keys.unwrap(), [3, 1, 2].map(Key::Integer));
    let statements = database.statements().into_iter();
    let order: Vec<_> = statements.map(|one| one.values[0].clone()).collect();
    assert_eq!(order, [1, 2, 3].map(SqlValue::Integer));
}

#[tokio::test]
async fn a_failure_takes_all_records_back() {
    let database = FakeDatabase::new(|statement| {
        if statement.values.first() == Some(&SqlValue::Integer(2)) {
            return Err(driver_error("Plain", "the disk is full"));
        }
        Ok(vec![vec![SqlValue::Integer(1)]])
    });
    let options = UpsertOptions::keep_vectors();
    let records = [note(1), note(2), note(3)];
    let error = notes(&database).upsert_with(&records, &options).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(!error.message().contains("disk"), "{error}");
    let events = database.events();
    assert_eq!(events.last(), Some(&Event::Rollback));
    assert_eq!(events.len(), 4, "nothing runs after the failure");
}

/// A mistake in the last record is found before the first one is sent.
#[tokio::test]
async fn a_wrong_record_reaches_no_database() {
    let options = UpsertOptions::keep_vectors();
    for (name, value) in [
        ("size", json!("1")),
        ("size", json!(u64::MAX)),
        ("text", json!(1)),
    ] {
        let database = keys();
        let mut wrong = note(2);
        wrong[name] = value;
        let records = [note(1), wrong];
        let result = notes(&database).upsert_with(&records, &options).await;
        assert!(result.is_err(), "{name}");
        assert_eq!(database.events(), Vec::new(), "{name}");
    }
}

/// A caller that stops leaves a transaction without an end, and the driver closes its connection.
#[tokio::test]
async fn a_caller_that_stops_keeps_nothing() {
    let database = keys();
    let collection = notes(&database);
    let (records, options) = ([note(1), note(2)], UpsertOptions::keep_vectors());
    let mut write = Box::pin(collection.upsert_with(&records, &options));
    assert!((&mut write).now_or_never().is_none());
    drop(write);
    let events = database.events();
    assert_eq!(events.last(), Some(&Event::Dropped));
    assert!(!events.contains(&Event::Commit));
}

#[tokio::test]
async fn a_write_without_a_key_is_no_success() {
    let database = FakeDatabase::default();
    let options = UpsertOptions::keep_vectors();
    let result = notes(&database).upsert_with(&[note(1)], &options).await;
    let error = result.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(database.events().last(), Some(&Event::Rollback));
}

/// The limit of the plain database is 3 keys in one statement.
#[tokio::test]
async fn many_keys_are_deleted_in_one_transaction() {
    let database = FakeDatabase::default();
    notes(&database).delete(0..7_i64).await.unwrap();
    let sizes: Vec<_> = database
        .statements()
        .iter()
        .map(|one| one.values.len())
        .collect();
    assert_eq!(sizes, [3, 3, 1]);
    let events = database.events();
    assert_eq!(
        (events.first(), events.last()),
        (Some(&Event::Begin), Some(&Event::Commit))
    );
}

#[tokio::test]
async fn a_table_that_is_not_ready_is_taken_back() {
    let database = FakeDatabase::default();
    let error = notes(&database).ensure_exists().await.unwrap_err();
    assert!(error.to_string().contains("Not ready."), "{error}");
    assert_eq!(database.events().last(), Some(&Event::Rollback));
}

#[tokio::test]
async fn a_closed_store_does_nothing_more() {
    let database = FakeDatabase::default();
    let store = store(&database);
    let collection = Collection::<Value>::open(&store, "notes", definition()).unwrap();
    store.close().await;
    store.close().await;
    assert_eq!(database.events(), [Event::Close]);
    let error = collection.delete([1_i64]).await.unwrap_err();
    assert!(error.to_string().contains("closed"), "{error}");
    let options = agent_framework_types::JsonMap::new();
    assert!(store.list_collections(&options).await.is_err());
    assert_eq!(database.events(), [Event::Close]);
}

#[tokio::test]
async fn a_store_does_not_close_the_database_of_the_program() {
    let database = FakeDatabase::default();
    let store = SqlStore::borrowed(Plain, Arc::new(database.clone()));
    store.close().await;
    assert_eq!(database.events(), Vec::new());
}

#[tokio::test]
async fn a_name_is_quoted_everywhere() {
    let database = FakeDatabase::with_rows(vec![vec![SqlValue::Integer(1)]]);
    let name = "a\"; DROP TABLE x; --";
    let store = store(&database);
    let collection = Collection::<Value>::open(&store, name, definition()).unwrap();
    collection.ensure_exists().await.unwrap();
    collection.ensure_deleted().await.unwrap();
    let options = agent_framework_types::JsonMap::new();
    store.delete_collection(name, &options).await.unwrap();
    let quoted = "\"a\"\"; DROP TABLE x; --\"";
    for Statement { text, .. } in database.statements() {
        assert!(text == "CHECK" || text.ends_with(quoted), "{text}");
    }
    assert!(Collection::<Value>::open(&store, "a\0b", definition()).is_err());
}
