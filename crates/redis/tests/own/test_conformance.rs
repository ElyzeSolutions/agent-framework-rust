//! The tests that each vector store runs.

use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_redis::{RedisConnection, RedisSettings, RedisStore, Storage};
use agent_framework_types::{JsonMap, Result};
use agent_framework_vectors::conformance::Suite;
use agent_framework_vectors::store::{
    Capabilities, ListRequest, RawCollection, RawSearch, SearchResults, StoredRecord, VectorStore,
};
use agent_framework_vectors::{Definition, Field, FieldType, Key};
use serde_json::{Value, json};

use crate::support::Fake;

/// The store has no search for parts of a text, and it can compare only numbers.
fn fitting(field: Field) -> Field {
    match field.ty() {
        Some(FieldType::DateTime) => Field::data(field.name(), FieldType::DateTime),
        Some(ty) if field.is_full_text_indexed() => Field::data(field.name(), ty.clone())
            .stored_as(field.storage_name())
            .indexed(),
        _ => field,
    }
}

fn suite() -> Suite {
    Suite::new()
        .adapt(fitting)
        .skip("list_order", "Redis sorts by one field. An own test has the order of null.")
        .skip(
            "hostile_values",
            "The index cannot keep the white space around a text, so the store refuses it. An own test has the other texts.",
        )
}

/// A hash has no null and no empty list. This store has a mark for them, so that the other checks can run.
#[derive(Clone)]
struct Marked<T>(T);

const NULL: &str = "<null>";
const EMPTY: &str = "<empty>";

fn replace(record: &mut StoredRecord, name: &str, old: &Value, new: &Value) {
    if let Some(value) = record.values.get_mut(name).filter(|value| *value == old) {
        value.clone_from(new);
    }
}

fn unmark(mut record: StoredRecord) -> StoredRecord {
    replace(&mut record, "note", &json!(NULL), &Value::Null);
    replace(&mut record, "tags", &json!([EMPTY]), &json!([]));
    record
}

impl VectorStore for Marked<RedisStore> {
    fn collection(
        &self,
        name: &str,
        definition: Arc<Definition>,
    ) -> Result<Arc<dyn RawCollection>> {
        Ok(Arc::new(Marked(self.0.collection(name, definition)?)))
    }

    fn list_collections<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<Vec<String>>> {
        self.0.list_collections(options)
    }

    fn delete_collection<'a>(
        &'a self,
        name: &'a str,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<()>> {
        self.0.delete_collection(name, options)
    }
}

impl RawCollection for Marked<Arc<dyn RawCollection>> {
    fn name(&self) -> &str {
        self.0.name()
    }

    fn definition(&self) -> &Arc<Definition> {
        self.0.definition()
    }

    fn capabilities(&self) -> &Capabilities {
        self.0.capabilities()
    }

    fn exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<bool>> {
        self.0.exists(options)
    }

    fn ensure_exists<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.0.ensure_exists(options)
    }

    fn ensure_deleted<'a>(&'a self, options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.0.ensure_deleted(options)
    }

    fn upsert<'a>(
        &'a self,
        mut records: Vec<StoredRecord>,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<Key>>> {
        for record in &mut records {
            replace(record, "note", &Value::Null, &json!(NULL));
            replace(record, "tags", &json!([]), &json!([EMPTY]));
        }
        self.0.upsert(records, options)
    }

    fn get<'a>(
        &'a self,
        keys: &'a [Key],
        vectors: bool,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            let records = self.0.get(keys, vectors, options).await?;
            Ok(records.into_iter().map(unmark).collect())
        })
    }

    fn list<'a>(
        &'a self,
        request: ListRequest,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<Vec<StoredRecord>>> {
        Box::pin(async move {
            let records = self.0.list(request, options).await?;
            Ok(records.into_iter().map(unmark).collect())
        })
    }

    fn delete<'a>(&'a self, keys: &'a [Key], options: &'a JsonMap) -> BoxFuture<'a, Result<()>> {
        self.0.delete(keys, options)
    }

    fn search<'a>(
        &'a self,
        request: RawSearch,
        options: &'a JsonMap,
    ) -> BoxFuture<'a, Result<SearchResults<StoredRecord>>> {
        Box::pin(async move {
            let results = self.0.search(request, options).await?;
            let metadata = results.metadata.clone();
            let mut found = results.collect().await?;
            for result in &mut found {
                result.record = unmark(std::mem::take(&mut result.record));
            }
            Ok(SearchResults::new(found).with_metadata(metadata))
        })
    }
}

async fn check(connection: RedisConnection) {
    let store = RedisStore::new(connection)
        .unwrap()
        .namespace("conformance")
        .unwrap();
    let report = suite().run(&store.clone().storage(Storage::Json)).await;
    println!("JSON\n{report}");
    report.assert();
    let reason = "The mark for a null is a text for a filter.";
    let suite = suite()
        .skip("filters", reason)
        .skip("filter_groups", reason);
    let report = suite.run(&Marked(store)).await;
    println!("HASH\n{report}");
    report.assert();
}

#[tokio::test]
async fn the_store_follows_the_contract() {
    let fake = Fake::new().await;
    check(fake.connection()).await;
    assert_eq!(fake.keys(), Vec::<String>::new());
}

#[tokio::test]
#[ignore = "needs a Redis server with Search and JSON in REDIS_VECTOR_TEST_URL"]
async fn a_real_server_follows_the_contract() {
    let url = std::env::var("REDIS_VECTOR_TEST_URL").unwrap();
    check(RedisConnection::new(&RedisSettings::new().url(url)).unwrap()).await;
}
