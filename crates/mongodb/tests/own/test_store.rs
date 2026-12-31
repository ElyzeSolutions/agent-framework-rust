//! What the store does in addition to Python.

use agent_framework_mongodb::{MongoSettings, MongoStore};
use agent_framework_types::ErrorKind;
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Definition, Field, FieldType, Filter, List};
use mongodb::bson::{Bson, doc};
use serde_json::{Value, json};

use crate::fixtures::{Table, keep, last, map, object_id, opened, ready, record, written};
use crate::support::Fake;

async fn found(table: &Table, filter: Filter) -> Vec<Value> {
    let found = table.list(List::new().filter(filter)).await.unwrap();
    found.iter().map(|record| record["id"].clone()).collect()
}

#[tokio::test]
async fn times_and_bytes_have_their_own_types() {
    let definition = Definition::new([
        Field::key("id", FieldType::Integer),
        Field::data("at", FieldType::DateTime).indexed(),
        Field::data("bytes", FieldType::Bytes),
    ]);
    let (fake, table) = opened("test", definition.unwrap()).await;
    let records = [
        map(json!({ "id": 1, "at": "2026-01-01T12:00:00.5Z", "bytes": "AQI=" })),
        map(json!({ "id": 2, "at": "2026-01-01T12:00:00+02:00", "bytes": null })),
    ];
    table.upsert_with(&records, &keep()).await.unwrap();
    let document = written(&fake).remove(0);
    assert!(matches!(document.get("at"), Some(Bson::DateTime(_))));
    assert!(matches!(document.get("bytes"), Some(Bson::Binary(_))));
    let read = table.get([1]).await.unwrap().remove(0);
    assert_eq!(read["bytes"], "AQI=");
    for (filter, expected) in [
        (Filter::lt("at", "2026-01-01T11:00:00Z"), vec![2]),
        (Filter::eq("at", "2026-01-01T13:00:00.500+01:00"), vec![1]),
        (Filter::eq("bytes", "AQI="), vec![1]),
    ] {
        assert_eq!(found(&table, filter.clone()).await, expected, "{filter:?}");
    }
    // Without a zone nobody knows the time.
    let wrong = map(json!({ "id": 3, "at": "2026-01-01T12:00:00", "bytes": null }));
    let error = table.upsert_with(&[wrong], &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

/// `$` in a pattern also fits before a line break at the end.
#[tokio::test]
async fn the_end_of_a_text_is_the_real_end() {
    let (_fake, table) = ready().await;
    let texts = ["an end", "an end\n", "a\0b", "$name", "a\nb"];
    let records = texts.iter().zip(1..);
    let records = records.map(|(text, id)| record(id, json!({ "text": text })));
    let records: Vec<_> = records.collect();
    table.upsert_with(&records, &keep()).await.unwrap();
    for (filter, expected) in [
        (Filter::ends_with("text", "end"), vec![1]),
        (Filter::contains_text("text", "a\0b"), vec![3]),
        (Filter::eq("text", "$name"), vec![4]),
        (Filter::starts_with("text", "$"), vec![4]),
        (Filter::starts_with("text", "b"), vec![]),
    ] {
        assert_eq!(found(&table, filter.clone()).await, expected, "{filter:?}");
    }
}

#[tokio::test]
async fn a_key_of_the_type_object_id_has_one_form() {
    let definition = Definition::new([
        Field::key("id", object_id()),
        Field::data("text", FieldType::Text),
    ]);
    let (_fake, table) = opened("test", definition.unwrap()).await;
    let (big, small) = ("AB".repeat(12), "ab".repeat(12));
    let value = map(json!({ "id": big, "text": "one" }));
    let keys = table.upsert_with(&[value], &keep()).await.unwrap();
    assert_eq!(keys, [small.as_str().into()]);
    let read = table.get([big.as_str()]).await.unwrap();
    assert_eq!(read[0]["id"], small);
    for wrong in ["", "ab", "$ne", "zz".repeat(12).as_str()] {
        let error = table.get([wrong]).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{wrong}");
    }
}

#[tokio::test]
async fn a_name_that_means_something_else_is_refused() {
    let fake = Fake::new().await;
    let store = MongoStore::new(fake.database().await);
    let none = map(json!({}));
    for name in ["", "a$b", "a\0b", "system.users"] {
        let exists = store.collection_exists(name, &none).await;
        assert_eq!(exists.unwrap_err().kind(), ErrorKind::InvalidValue);
        let deleted = store.delete_collection(name, &none).await;
        assert_eq!(deleted.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
    for name in ["$where", "a.b", "", "a\0b", "__af_vector_search_score"] {
        let fields = Definition::new([
            Field::key("id", FieldType::Integer),
            Field::data("text", FieldType::Text).stored_as(name),
        ]);
        // The definition can refuse a name before the store does.
        let Ok(fields) = fields else { continue };
        let table = Table::open(&store, "test", fields).map(drop);
        assert_eq!(table.unwrap_err().kind(), ErrorKind::InvalidValue, "{name}");
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn an_option_of_a_field_is_checked() {
    let fake = Fake::new().await;
    let store = MongoStore::new(fake.database().await);
    for options in [
        json!({ "index_name": " " }),
        json!({ "index_name": 1 }),
        json!({ "other": 1 }),
        json!("name"),
    ] {
        let vector = Field::vector("vector", 2).provider_option("mongodb", options.clone());
        let fields = [Field::key("id", FieldType::Integer), vector];
        let table = Table::open(&store, "test", Definition::new(fields).unwrap());
        assert!(table.map(drop).is_err(), "{options}");
    }
}

/// The driver does not add it to a command of ours.
#[tokio::test]
async fn the_write_concern_of_the_program_goes_along() {
    let fake = Fake::new().await;
    let uri = format!("{}&w=majority&journal=true", fake.uri());
    let settings = MongoSettings::new().uri(uri).database_name("vectors");
    let store = MongoStore::connect(&settings).await.unwrap();
    let table = Table::open(&store, "test", crate::fixtures::definition()).unwrap();
    let records = [record(1, json!({}))];
    table.upsert_with(&records, &keep()).await.unwrap();
    let command = last(&fake, "update");
    let concern = command.get_document("writeConcern").unwrap();
    assert_eq!(*concern, doc! { "w": "majority", "j": true });
}

/// The server takes no command above 48 MB, and no document in it above 16 MiB.
#[tokio::test]
async fn big_records_go_in_more_than_one_command() {
    let (fake, table) = ready().await;
    let text = "x".repeat(6 * 1024 * 1024);
    let records = (1..=5).map(|id| record(id, json!({ "text": text })));
    let records: Vec<_> = records.collect();
    let keys = table.upsert_with(&records, &keep()).await.unwrap();
    assert_eq!(keys.len(), 5);
    let commands = fake.commands("update");
    let sizes = commands
        .iter()
        .map(|it| it.get_array("updates").unwrap().len());
    assert_eq!(sizes.collect::<Vec<_>>(), [2, 2, 1]);
    assert_eq!(fake.table("test").documents.len(), 5);
}
