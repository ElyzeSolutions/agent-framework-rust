//! Databases and containers come and go.

use agent_framework_cosmos::CosmosStore;
use agent_framework_vectors::Collection;
use agent_framework_vectors::store::VectorStore;
use serde_json::{Value, json};

use crate::support::vectors::{Table, collection, definition, open, store, write};
use crate::support::vectors::{keys, record};
use crate::support::{Fake, Seen, Trouble};

fn lines(fake: &Fake) -> Vec<String> {
    let seen = fake.seen().into_iter();
    seen.map(|seen| format!("{} {}", seen.method, seen.path))
        .collect()
}

#[tokio::test]
async fn test_ensure_existing_and_create_absent() {
    let fake = Fake::new();
    open(&store(&fake), definition())
        .unwrap()
        .ensure_exists()
        .await
        .unwrap();
    let created = fake.creations();
    assert_eq!(created.len(), 1);
    let expected = json!({ "paths": ["/id"], "kind": "Hash", "version": 2 });
    assert_eq!(created[0].body["partitionKey"], expected);
    for name in ["vectorEmbeddingPolicy", "indexingPolicy"] {
        assert!(created[0].body[name].is_object());
    }
    fake.forget();
    let table = open(&store(&fake), definition()).unwrap();
    table.ensure_exists().await.unwrap();
    assert_eq!(lines(&fake), ["GET dbs/db1", "GET dbs/db1/colls/items"]);
}

/// The description of the container that another program made.
async fn description() -> Value {
    collection().await.0.spec("items")
}

#[tokio::test]
async fn test_ensure_handles_create_race_and_revalidates_winner() {
    for is_good in [true, false] {
        let mut spec = description().await;
        if !is_good {
            spec["vectorEmbeddingPolicy"] = Value::Null;
        }
        let fake = Fake::new();
        let is_creation = |seen: &Seen| seen.method == "POST" && seen.path.ends_with("/colls");
        let winner = Trouble::Before(Box::new(move |fake| fake.add_table("items", spec)));
        fake.trouble(is_creation, winner);
        let table = open(&store(&fake), definition()).unwrap();
        assert_eq!(table.ensure_exists().await.is_ok(), is_good);
        assert_eq!(fake.creations().len(), 1);
    }
}

fn new_database(fake: &Fake) -> Table {
    let store = CosmosStore::new(fake.client(), "db").unwrap();
    open(&store.with_database_creation(), definition()).unwrap()
}

#[tokio::test]
async fn test_database_creation_is_explicit() {
    let fake = Fake::new();
    let store = CosmosStore::new(fake.client(), "db").unwrap();
    let error = open(&store, definition()).unwrap().exists().await;
    assert!(error.is_err());
    assert_eq!(fake.databases(), ["db1"]);
    let table = new_database(&fake);
    fake.forget();
    assert!(!table.exists().await.unwrap());
    assert!(!table.exists().await.unwrap());
    assert_eq!(fake.databases(), ["db1", "db"]);
    let creations = lines(&fake);
    let creations = creations.iter().filter(|line| *line == "POST dbs");
    assert_eq!(creations.count(), 1);
}

#[tokio::test]
async fn test_database_creation_race_uses_existing_database() {
    let fake = Fake::new();
    let is_creation = |seen: &Seen| seen.method == "POST" && seen.path == "dbs";
    let winner = Trouble::Before(Box::new(|fake| fake.add_database("db")));
    fake.trouble(is_creation, winner);
    assert!(!new_database(&fake).exists().await.unwrap());
    let expected = [
        "GET dbs/db",
        "POST dbs",
        "GET dbs/db",
        "GET dbs/db/colls/items",
    ];
    assert_eq!(lines(&fake), expected);
}

#[tokio::test]
async fn test_collection_exists_and_delete_lifecycle() {
    let (fake, table) = collection().await;
    assert!(table.exists().await.unwrap());
    table.ensure_deleted().await.unwrap();
    assert!(!table.exists().await.unwrap());
    fake.forget();
    table.ensure_deleted().await.unwrap();
    assert_eq!(lines(&fake), ["DELETE dbs/db1/colls/items"]);
}

#[tokio::test]
async fn test_store_children_share_database_and_do_not_reload_settings() {
    let fake = Fake::new();
    for name in ["one", "two", "three"] {
        fake.table(name, &["/id"]);
    }
    fake.set_page(2);
    let store = store(&fake);
    let options = agent_framework_core::types::JsonMap::new();
    let names = store.list_collections(&options).await.unwrap();
    assert_eq!(names, ["one", "three", "two"]);
    assert!(store.collection_exists("one", &options).await.unwrap());
    assert!(!store.collection_exists("missing", &options).await.unwrap());
    store.delete_collection("missing", &options).await.unwrap();
    let table = open(&store, definition()).unwrap();
    assert!(!table.exists().await.unwrap());
    let asked = lines(&fake);
    let asked = asked.iter().filter(|line| *line == "GET dbs/db1");
    assert_eq!(asked.count(), 1);
}

/// How often the store read the description of a container.
fn looks(fake: &Fake, name: &str) -> usize {
    let line = format!("GET dbs/db1/colls/{name}");
    lines(fake).iter().filter(|seen| **seen == line).count()
}

async fn put(table: &Table, key: &str) {
    write(table, &[record(key, json!({}))]).await;
    assert_eq!(keys(&table.get([key]).await.unwrap()), [key]);
}

#[tokio::test]
async fn test_store_delete_invalidates_same_name_children_only() {
    let fake = Fake::new();
    let store = store(&fake);
    let first = open(&store, definition()).unwrap();
    let sibling = open(&store, definition()).unwrap();
    let other: Table = Collection::open(&store, "other", definition()).unwrap();
    for table in [&first, &sibling, &other] {
        table.ensure_exists().await.unwrap();
        put(table, "a").await;
    }
    let options = agent_framework_core::types::JsonMap::new();
    store.delete_collection("items", &options).await.unwrap();
    first.ensure_exists().await.unwrap();
    fake.forget();
    for table in [&first, &sibling, &other] {
        put(table, "b").await;
        put(table, "c").await;
    }
    // The first one looked when it made the container again.
    assert_eq!((looks(&fake, "items"), looks(&fake, "other")), (1, 0));
}

#[tokio::test]
async fn test_child_delete_invalidates_same_name_sibling() {
    let fake = Fake::new();
    let store = store(&fake);
    let [first, sibling] = [(); 2].map(|()| open(&store, definition()).unwrap());
    first.ensure_exists().await.unwrap();
    put(&first, "a").await;
    put(&sibling, "b").await;
    first.ensure_deleted().await.unwrap();
    // Another program makes a container that does not fit.
    let mut spec = description().await;
    spec["partitionKey"]["paths"] = json!(["/tenant"]);
    fake.add_table("items", spec);
    for table in [&first, &sibling] {
        let error = table.get(["a"]).await.unwrap_err();
        assert!(error.message().contains("partition key"), "{error}");
    }
}
