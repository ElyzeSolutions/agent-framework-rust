//! Makes the indexes for search and waits for them.

use agent_framework_types::{ErrorKind, JsonMap, Result};
use mongodb::bson::{Document, doc};
use serde_json::json;

use crate::fixtures::{Table, collection, map, one_vector, opened, text_index};
use crate::support::tables::{Table as Documents, Tables};
use crate::support::{Fake, Trouble};

async fn ensure(table: &Table, options: JsonMap) -> Result<()> {
    table.raw().ensure_exists(&options).await
}

fn index(definition: Document, status: &str) -> Document {
    doc! {
        "name": "text_vector_index",
        "type": "vectorSearch",
        "queryable": status == "READY",
        "status": status,
        "latestDefinition": definition,
        "extraStatusMetadata": { "ignored": true },
    }
}

/// The server has the collection `test` with one index.
fn put(tables: &mut Tables, index: Document, building: usize) {
    let known = Documents {
        searches: vec![index],
        building,
        ..Documents::default()
    };
    tables.all.insert("test".to_owned(), known);
}

async fn with_index(index: Document, building: usize) -> (Fake, Table) {
    let (fake, table) = opened("test", one_vector()).await;
    fake.change(|tables| put(tables, index, building));
    (fake, table)
}

#[tokio::test]
async fn test_index_semantics_ignore_order_and_status_metadata() {
    let mut reordered = text_index();
    reordered.get_array_mut("fields").unwrap().reverse();
    let (fake, table) = with_index(index(reordered, "READY"), 0).await;
    ensure(&table, JsonMap::new()).await.unwrap();
    assert_eq!(fake.commands("createSearchIndexes").len(), 0);
}

#[tokio::test]
async fn test_incompatible_index_rejected() {
    let mut other = text_index();
    let fields = other.get_array_mut("fields").unwrap();
    let vector = fields[0].as_document_mut().unwrap();
    vector.insert("numDimensions", 42);
    let (_fake, table) = with_index(index(other, "READY"), 0).await;
    let error = ensure(&table, JsonMap::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("does not match"), "{error}");
}

#[tokio::test]
async fn test_create_collection_and_indexes_with_readiness_poll() {
    let (fake, table) = collection().await;
    let slow = |tables: &mut Tables| tables.all.get_mut("test").unwrap().building = 4;
    fake.trouble("createSearchIndexes", Trouble::Before(Box::new(slow)));
    let options = map(json!({ "poll_interval": 0.001 }));
    ensure(&table, options).await.unwrap();
    assert_eq!(fake.commands("create").len(), 1);
    let commands = fake.commands("createSearchIndexes");
    let names = commands.iter().map(|command| {
        let models = command.get_array("indexes").unwrap();
        let model = models[0].as_document().unwrap();
        model.get_str("name").unwrap().to_owned()
    });
    let names: Vec<_> = names.collect();
    assert_eq!(names.len(), 2);
    assert_eq!(names[0], "text_vector_index");
    assert!(names[1].starts_with("af_dense_image_"));
    // One question before each new index, and then more than one until the first is ready.
    assert!(fake.commands("aggregate").len() > 5);
}

#[tokio::test]
async fn test_collection_and_index_races_are_reconciled() {
    let (fake, table) = opened("test", one_vector()).await;
    let made = |tables: &mut Tables| {
        tables.all.insert("test".to_owned(), Documents::default());
    };
    fake.trouble("create", Trouble::Before(Box::new(made)));
    let made = |tables: &mut Tables| put(tables, index(text_index(), "READY"), 0);
    fake.trouble("createSearchIndexes", Trouble::Before(Box::new(made)));
    let options = map(json!({ "poll_interval": 0.001 }));
    ensure(&table, options).await.unwrap();
    assert_eq!(fake.commands("create").len(), 1);
    assert_eq!(fake.commands("createSearchIndexes").len(), 1);
}

#[tokio::test]
async fn test_index_readiness_timeout_is_bounded() {
    let index = index(text_index(), "BUILDING");
    let (_fake, table) = with_index(index, usize::MAX).await;
    let options = map(json!({ "index_timeout": 0.02, "poll_interval": 0.001 }));
    let error = ensure(&table, options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::TimedOut);
    assert!(error.to_string().contains("not queryable"), "{error}");
    assert!(error.to_string().contains("'BUILDING'"), "{error}");
}

#[tokio::test]
async fn test_index_terminal_failure_stops_polling() {
    let (fake, table) = with_index(index(text_index(), "FAILED"), 0).await;
    let options = map(json!({ "index_timeout": 60, "poll_interval": 0.001 }));
    let error = ensure(&table, options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert!(error.to_string().contains("terminal status"), "{error}");
    assert_eq!(fake.commands("aggregate").len(), 2);
}
