//! Tests with a real server. `SQL_SERVER_TEST_CONNECTION_STRING` has the address of a test database with the type `VECTOR`, for a user that
//! can make tables in the schema `dbo`.

use std::sync::Arc;

use agent_framework_sql_server::SqlServerStore;
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, GetOptions, InMemoryStore, Key, List, Metric,
    Order, Search, SearchResult, UpsertOptions,
};
use serde_json::{Value, json};
use tiberius::{Client, Config, SqlBrowser};
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncWriteCompatExt;
use uuid::Uuid;

fn address() -> String {
    std::env::var("SQL_SERVER_TEST_CONNECTION_STRING").unwrap()
}

/// Runs a test with a new table, and deletes the table also when the test fails.
async fn with_table<F: Future<Output = ()> + Send + 'static>(
    name: &str,
    definition: Definition,
    test: impl FnOnce(SqlServerStore, Arc<Collection<Value>>) -> F,
) {
    let store = SqlServerStore::builder().connection_string(address());
    let store = store.build().unwrap();
    let table = Arc::new(Collection::<Value>::open(&store, name, definition).unwrap());
    assert!(!table.exists().await.unwrap());
    table.ensure_exists().await.unwrap();
    let result = tokio::spawn(test(store.clone(), Arc::clone(&table))).await;
    table.ensure_deleted().await.unwrap();
    assert!(!table.exists().await.unwrap());
    result.unwrap();
}

fn new_name(start: &str) -> String {
    format!("{start}_{}", Uuid::new_v4().simple())
}

async fn write(collection: &Collection<Value>, records: &[Value]) -> Vec<Key> {
    let options = UpsertOptions::keep_vectors();
    collection.upsert_with(records, &options).await.unwrap()
}

async fn found(collection: &Collection<Value>, search: Search) -> Vec<SearchResult<Value>> {
    let results = collection.search(search).await.unwrap();
    results.collect().await.unwrap()
}

fn ids(rows: &[Value]) -> Vec<&str> {
    rows.iter().map(|row| row["id"].as_str().unwrap()).collect()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in SQL_SERVER_TEST_CONNECTION_STRING"]
async fn test_typed_lifecycle_crud_search_and_portable_filters() {
    let name = format!("{}_]';--", new_name("af_sql_test"));
    let fields = [
        Field::key("id", FieldType::Text).stored_as("record]id"),
        Field::data("text", FieldType::Text).stored_as("body [text]"),
        Field::data("count", FieldType::Integer).indexed(),
        Field::vector("embedding", 3),
    ];
    let table = name.clone();
    with_table(&name, Definition::new(fields).unwrap(), |store, notes| async move {
        let options = JsonMap::new();
        notes.ensure_exists().await.unwrap();
        assert!(store.collection_exists(&table, &options).await.unwrap());
        let names = store.list_collections(&options).await.unwrap();
        assert!(names.contains(&table));
        let note = |id: &str, text: &str, count: Value, embedding: Value| {
            json!({"id": id, "text": text, "count": count, "embedding": embedding})
        };
        let keys = write(
            &notes,
            &[
                note("same", "literal %_[ab]! sample", json!(1), json!([1, 0, 0])),
                note("other", "other [ab] sample", json!(2), json!([0, 1, 0])),
                note("null", "no embedding", Value::Null, Value::Null),
            ],
        )
        .await;
        assert_eq!(keys, ["same", "other", "null"].map(Key::from));
        let read = notes.get(["other", "absent", "same", "same"]).await.unwrap();
        assert_eq!(ids(&read), ["other", "same", "same"]);
        let vectors = GetOptions::new().include_vectors();
        let read = notes.get_with(["same"], &vectors).await.unwrap();
        assert_eq!(read[0]["embedding"], json!([1.0, 0.0, 0.0]));
        for (filter, expected) in [
            (Filter::is_null("count"), "null"),
            (Filter::not_in("count", [json!(1), Value::Null]), "other"),
            (Filter::contains_text("text", "%_[ab]!"), "same"),
        ] {
            let read = notes.list(List::new().filter(filter)).await.unwrap();
            assert_eq!(ids(&read), [expected]);
        }
        let search = Search::vector(vec![1.0_f32, 0.0, 0.0])
            .filter(!Filter::gt("count", 1))
            .score_threshold(0.2)
            .top(1);
        let results = found(&notes, search).await;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].record["id"], "same");
        assert!(results[0].score.unwrap().abs() < 1e-6);
        assert!(results[0].record.get("embedding").is_none());
        write(&notes, &[note("same", "updated", json!(4), json!([0, 1, 0]))]).await;
        assert_eq!(notes.get(["same"]).await.unwrap()[0]["text"], "updated");
        notes.delete(["missing", "other"]).await.unwrap();
        let list = List::new().order_by("count", Order::Descending);
        assert_eq!(ids(&notes.list(list).await.unwrap()), ["same", "null"]);
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in SQL_SERVER_TEST_CONNECTION_STRING"]
async fn test_generated_key_and_vector_metrics() {
    let fields = [
        Field::key("id", FieldType::Integer).auto_generated(),
        Field::data("text", FieldType::Text),
        Field::vector("embedding", 3).metric(Metric::DotProduct),
    ];
    let definition = Definition::new(fields).unwrap();
    with_table(
        &new_name("af_sql_generated"),
        definition,
        |_, items| async move {
            let records = [
                json!({"text": "same", "embedding": [1, 0, 0]}),
                json!({"text": "opposite", "embedding": [-1, 0, 0]}),
            ];
            let keys = write(&items, &records).await;
            assert!(matches!(keys[..], [Key::Integer(_), Key::Integer(_)]));
            let search = Search::vector(vec![1.0_f32, 0.0, 0.0]).score_threshold(0.5);
            let results = found(&items, search).await;
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].record["id"], keys[0].to_json());
            assert!((results[0].score.unwrap() - 1.0).abs() < 1e-6);
            // The server makes the numbers, so a new one of the program is refused, and a known one is not.
            let options = UpsertOptions::keep_vectors();
            let strange = [json!({"id": 1000, "text": "new", "embedding": null})];
            let error = items.upsert_with(&strange, &options).await.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Unsupported);
            let known = json!({"id": keys[0].to_json(), "text": "changed", "embedding": null});
            assert_eq!(write(&items, &[known]).await, keys[..1]);
        },
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in SQL_SERVER_TEST_CONNECTION_STRING"]
async fn test_portable_scalar_filters_match_in_memory() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text),
        Field::data("count", FieldType::Integer),
        Field::data("flag", FieldType::Bool),
        Field::vector("embedding", 3),
    ];
    let definition = Definition::new(fields).unwrap();
    let memory = Collection::<Value>::open(&InMemoryStore::new(), "memory", definition.clone());
    let memory = memory.unwrap();
    memory.ensure_exists().await.unwrap();
    with_table(&new_name("af_sql_filters"), definition, |_, items| async move {
        let rows = [
            json!({"id": "alpha", "text": "A[ab]%_! ", "count": 1, "flag": true, "embedding": [1, 0, 0]}),
            json!({"id": "beta", "text": "Aabx", "count": 2, "flag": false, "embedding": [0, 1, 0]}),
            json!({"id": "null", "text": null, "count": null, "flag": null, "embedding": null}),
        ];
        write(&items, &rows).await;
        write(&memory, &rows).await;
        for filter in [
            Filter::eq("text", "A[ab]%_! "),
            Filter::ne("text", "A[ab]%_! "),
            // The server says that these two are equal.
            Filter::eq("text", "A[ab]%_!"),
            Filter::contains_text("text", "[ab]%_!"),
            Filter::starts_with("text", "A["),
            Filter::starts_with("text", "a"),
            Filter::ends_with("text", "! "),
            Filter::gt("count", 1),
            Filter::gt("count", 1.5),
            Filter::lt("count", 1e300),
            Filter::between("count", 1, 2),
            Filter::is_in("count", [json!(2), Value::Null]),
            Filter::not_in("count", [json!(2), Value::Null]),
            Filter::eq("count", true),
            Filter::ne("flag", 1),
            Filter::is_null("text"),
            !Filter::gt("count", 1),
        ] {
            let name = format!("{filter:?}");
            let list = || List::new().filter(filter.clone());
            let expected = memory.list(list()).await.unwrap();
            let actual = items.list(list()).await.unwrap();
            assert_eq!(ids(&actual), ids(&expected), "{name}");
        }
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the address of a test database in SQL_SERVER_TEST_CONNECTION_STRING"]
async fn test_failed_batch_rolls_back_without_losing_prior_committed_write() {
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("count", FieldType::Integer),
        Field::vector("embedding", 3),
    ];
    let definition = Definition::new(fields).unwrap();
    let name = new_name("af_sql_tx");
    let table = name.clone();
    with_table(&name, definition, |_, items| async move {
        // A rule that the store does not know refuses the second record.
        let config = Config::from_ado_string(&address()).unwrap();
        let stream = TcpStream::connect_named(&config).await.unwrap();
        let mut admin = Box::pin(Client::connect(config, stream.compat_write()))
            .await
            .unwrap();
        let rule = format!("ALTER TABLE [dbo].[{table}] ADD CHECK ([count] >= 0)");
        admin.execute(rule, &[]).await.unwrap();
        let record =
            |id: &str, count: i64| json!({"id": id, "count": count, "embedding": [1, 0, 0]});
        write(&items, &[record("prior", 1)]).await;
        let options = UpsertOptions::keep_vectors();
        let records = [record("new", 2), record("invalid", -1)];
        let error = items.upsert_with(&records, &options).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(format!("{error:?}").contains("547"), "{error:?}");
        assert_eq!(ids(&items.list(List::new()).await.unwrap()), ["prior"]);
    })
    .await;
}
