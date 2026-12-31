//! Tests with a real server. `POSTGRES_TEST_CONNECTION_STRING` has the address of a test database with the extension `vector`, for a user
//! that can make a schema, without TLS.

mod index;
mod records;
mod search;
mod settings;

use std::sync::Arc;

use agent_framework_postgres::PostgresStore;
use agent_framework_vectors::{Collection, Definition, Search, SearchResult, UpsertOptions};
use serde_json::Value;
use tokio_postgres::{Client, NoTls};
use uuid::Uuid;

/// A schema of its own for each test.
pub struct Database {
    pub admin: Client,
    pub address: String,
    pub schema: String,
}

impl Database {
    pub fn store(&self) -> PostgresStore {
        let builder = PostgresStore::builder().connection_string(self.address.as_str());
        builder.schema(self.schema.as_str()).build().unwrap()
    }

    /// Opens a collection, and makes its table.
    pub async fn create(&self, definition: Definition) -> Collection<Value> {
        let collection = Collection::open(&self.store(), None, definition).unwrap();
        collection.ensure_exists().await.unwrap();
        collection
    }
}

/// Runs a test with a new schema, and deletes the schema also when the test fails.
pub async fn with_database<F: Future<Output = ()> + Send + 'static>(
    test: impl FnOnce(Arc<Database>) -> F,
) {
    let address = std::env::var("POSTGRES_TEST_CONNECTION_STRING").unwrap();
    let (admin, connection) = tokio_postgres::connect(&address, NoTls).await.unwrap();
    tokio::spawn(connection);
    let schema = format!("af_pg_test_{}", Uuid::new_v4().simple());
    admin
        .batch_execute(&format!("CREATE SCHEMA {schema}"))
        .await
        .unwrap();
    let database = Arc::new(Database {
        admin,
        address,
        schema,
    });
    let result = tokio::spawn(test(Arc::clone(&database))).await;
    let drop = format!("DROP SCHEMA {} CASCADE", database.schema);
    database.admin.batch_execute(&drop).await.unwrap();
    result.unwrap();
}

pub async fn write(collection: &Collection<Value>, records: &[Value]) {
    let options = UpsertOptions::keep_vectors();
    collection.upsert_with(records, &options).await.unwrap();
}

pub async fn found(collection: &Collection<Value>, search: Search) -> Vec<SearchResult<Value>> {
    let results = collection.search(search).await.unwrap();
    results.collect().await.unwrap()
}

pub fn ids(results: &[SearchResult<Value>]) -> Vec<&str> {
    let ids = results.iter().map(|result| result.record["id"].as_str());
    ids.map(Option::unwrap).collect()
}
