//! Failures of the driver and the end of a store.

use std::error::Error as _;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_sql::testing::{Event, FakeDatabase};
use agent_framework_sql::{Database, Row, Statement, Transaction, driver_error};
use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::{ErrorKind, JsonMap, Result};
use agent_framework_vectors::Collection;
use agent_framework_vectors::store::VectorStore;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::conftest::{definition, documents, record, store, write};

/// A database whose transactions cannot end well.
struct Broken(FakeDatabase);

struct BrokenTransaction(Box<dyn Transaction>);

fn broken(text: &'static str) -> Result<()> {
    Err(driver_error("SQL Server", text))
}

impl Database for Broken {
    fn query<'a>(&'a self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        self.0.query(statement)
    }

    fn begin(&self) -> BoxFuture<'_, Result<Box<dyn Transaction>>> {
        Box::pin(async {
            let transaction = BrokenTransaction(self.0.begin().await?);
            Ok(Box::new(transaction) as Box<dyn Transaction>)
        })
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        self.0.close()
    }
}

impl Transaction for BrokenTransaction {
    fn query<'a>(&'a mut self, statement: &'a Statement) -> BoxFuture<'a, Result<Vec<Row>>> {
        self.0.query(statement)
    }

    fn commit(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async { broken("commit failed") })
    }

    fn rollback(self: Box<Self>) -> BoxFuture<'static, Result<()>> {
        Box::pin(async { broken("rollback failed") })
    }
}

async fn write_to_broken(database: FakeDatabase) -> agent_framework_types::Error {
    let store = SqlServerStore::builder().database(Arc::new(Broken(database)));
    let store = store.build().unwrap();
    let documents = Collection::<Value>::open(&store, None, definition()).unwrap();
    let records = [record("one", json!({}))];
    write(&documents, &records).await.unwrap_err()
}

#[tokio::test]
async fn test_driver_error_is_chained_and_owned_connection_rolled_back() {
    let database = FakeDatabase::new(|statement| {
        if statement.values[0] == "invalid" {
            return Err(driver_error("SQL Server", "constraint violation"));
        }
        Ok(vec![vec![statement.values[0].clone()]])
    });
    let records = ["first", "invalid"].map(|id| record(id, json!({})));
    let error = write(&documents(&database), &records).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(error.source().unwrap().to_string(), "constraint violation");
    let events = database.events();
    assert_eq!(events.len(), 4);
    assert_eq!(events.last(), Some(&Event::Rollback));
}

#[tokio::test]
async fn test_commit_failure_rolls_back_and_closes_connection() {
    let database = FakeDatabase::with_rows(vec![vec!["one".into()]]);
    let error = write_to_broken(database.clone()).await;
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(error.source().unwrap().to_string(), "commit failed");
    // The driver closes a connection that is dropped in a transaction, and the server takes the changes back.
    assert_eq!(database.events().last(), Some(&Event::Dropped));
}

#[tokio::test]
async fn test_cleanup_failure_during_rollback_preserves_original_error() {
    let database = FakeDatabase::new(|_| Err(driver_error("SQL Server", "operation error")));
    let error = write_to_broken(database.clone()).await;
    assert_eq!(error.source().unwrap().to_string(), "operation error");
    assert_eq!(database.events().last(), Some(&Event::Dropped));
}

#[tokio::test]
async fn test_connection_failure_is_chained_and_worker_shuts_down() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let address = format!("Server=127.0.0.1,{port};UID=a;PWD=private-test-value");
    let store = SqlServerStore::builder().connection_string(address);
    let store = store.build().unwrap();
    let options = JsonMap::new();
    let list = tokio::time::timeout(Duration::from_secs(20), store.list_collections(&options));
    let error = list.await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.source().is_some());
    assert!(!format!("{error:?}").contains("private-test-value"));
    store.close().await;
    let error = store.list_collections(&options).await.unwrap_err();
    assert!(error.to_string().contains("closed"));
}

#[tokio::test]
async fn test_store_children_share_ownership_without_closing_worker() {
    let database = FakeDatabase::with_rows(vec![vec!["existing".into()]]);
    let (store, options) = (store(&database), JsonMap::new());
    let open = || Collection::<Value>::open(&store, None, definition()).unwrap();
    drop(open());
    assert_eq!(
        store.list_collections(&options).await.unwrap(),
        ["existing"]
    );
    let child = open();
    store.close().await;
    assert!(child.exists().await.is_err());
    assert_eq!(database.events().len(), 1);
}
