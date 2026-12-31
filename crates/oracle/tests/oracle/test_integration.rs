//! A test with a real server. `ORACLE_TEST_DSN`, `ORACLE_TEST_USER` and `ORACLE_TEST_PASSWORD` have a schema with the type `VECTOR` that a
//! test can change.

use agent_framework_oracle::OracleStore;
use agent_framework_types::JsonMap;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{
    Collection, Definition, Element, Field, FieldType, Filter, GetOptions, Key, List, Metric,
    Order, Search, SearchResult,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::conftest::write;

fn real_store() -> OracleStore {
    let setting = |name: &str| std::env::var(format!("ORACLE_TEST_{name}")).unwrap();
    let builder = OracleStore::builder().dsn(setting("DSN"));
    let builder = builder.user(setting("USER")).password(setting("PASSWORD"));
    builder.build().unwrap()
}

async fn found(collection: &Collection<Value>, search: Search) -> Vec<SearchResult<Value>> {
    let results = collection.search(search).await.unwrap();
    results.collect().await.unwrap()
}

fn ids(rows: &[Value]) -> Vec<&str> {
    rows.iter().map(|row| row["id"].as_str().unwrap()).collect()
}

async fn lifecycle(store: OracleStore, table: String, items: Collection<Value>) {
    items.ensure_exists().await.unwrap();
    let names = store.list_collections(&JsonMap::new()).await.unwrap();
    assert!(names.contains(&table));
    let first = json!({"id": "first", "text": "100%_! literal", "amount": 1, "flag": true,
        "embedding": [1.0, 0.0, 0.0], "second": [1.0, 0.0, 0.0]});
    let second = json!({"id": "second", "text": "unrelated", "amount": 2, "flag": false,
        "embedding": [0.0, 1.0, 0.0], "second": [0.0, 1.0, 0.0]});
    let keys = write(&items, &[first.clone(), second.clone()]).await;
    assert_eq!(keys.unwrap(), ["first", "second"].map(Key::from));
    let vectors = GetOptions::new().include_vectors();
    let read = items
        .get_with(["second", "first", "second"], &vectors)
        .await;
    assert_eq!(read.unwrap(), [second.clone(), first.clone(), second]);
    let largest = List::new()
        .filter(Filter::gte("amount", 1))
        .order_by("amount", Order::Descending)
        .top(1);
    assert_eq!(ids(&items.list(largest).await.unwrap()), ["second"]);
    let pattern = List::new().filter(Filter::contains_text("text", "%_"));
    assert_eq!(ids(&items.list(pattern).await.unwrap()), ["first"]);

    let near = || Search::vector(vec![1.0_f32, 0.0, 0.0]);
    let search = near().filter(Filter::eq("flag", true));
    let results = found(&items, search.score_threshold(0.1)).await;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record["id"], "first");
    assert!(results[0].score.unwrap().abs() < 1e-6);
    let search = near().vector_field("second").score_threshold(0.5);
    let results = found(&items, search.include_vectors()).await;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].record, first);
    assert!((results[0].score.unwrap() - 1.0).abs() < 1e-6);

    let mut updated = first;
    updated["text"] = json!("updated");
    write(&items, &[updated]).await.unwrap();
    assert_eq!(items.get(["first"]).await.unwrap()[0]["text"], "updated");
    items.delete(["first", "second"]).await.unwrap();
    let left = items.list(List::new()).await.unwrap();
    assert_eq!(left, Vec::<Value>::new());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a test database in ORACLE_TEST_DSN, ORACLE_TEST_USER and ORACLE_TEST_PASSWORD"]
async fn test_oracle_vector_lifecycle_crud_filters_and_search() {
    let second = Field::vector("second", 3).element(Element::Float64);
    let fields = [
        Field::key("id", FieldType::Text).stored_as("DOC_ID"),
        Field::data("text", FieldType::Text).stored_as("BODY"),
        Field::data("amount", FieldType::Integer),
        Field::data("flag", FieldType::Bool),
        Field::vector("embedding", 3),
        second.metric(Metric::DotProduct),
    ];
    let definition = Definition::new(fields).unwrap();
    let table = format!("AF_ORACLE_TEST_{}", Uuid::new_v4().simple());
    let store = real_store();
    let items = Collection::<Value>::open(&store, table.as_str(), definition).unwrap();
    assert!(!items.exists().await.unwrap());
    items.ensure_exists().await.unwrap();
    // The table goes away also when the test fails.
    let test = tokio::spawn(lifecycle(store, table, items.clone())).await;
    items.ensure_deleted().await.unwrap();
    assert!(!items.exists().await.unwrap());
    test.unwrap();
}
