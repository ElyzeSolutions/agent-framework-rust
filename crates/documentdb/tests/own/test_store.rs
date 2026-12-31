//! What the store does in addition to Python.

use agent_framework_documentdb::DocumentDbStore;
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::{Filter, List, Order};
use serde_json::{Value, json};

use crate::fixtures::{Table, collection, keep, record};
use crate::support::{Fake, Trouble};

async fn found(table: &Table, filter: Filter) -> Vec<Value> {
    let found = table.list(List::new().filter(filter)).await.unwrap();
    found.iter().map(|record| record["id"].clone()).collect()
}

/// The service looks into a list for each test, so a null or a list in a list can fit by mistake.
#[tokio::test]
async fn a_test_of_a_list_does_not_mix_the_list_and_its_items() {
    let (_fake, table) = collection().await;
    let records = [
        record("a", json!({ "tags": ["x", null] })),
        record("b", json!({ "tags": null })),
        record("c", json!({ "tags": ["x"] })),
        record("d", json!({ "tags": [["x"]] })),
        record("e", json!({ "tags": [] })),
    ];
    table.upsert_with(&records, &keep()).await.unwrap();
    let not = |filter: Filter| !filter;
    for (filter, expected) in [
        (Filter::is_null("tags"), json!(["b"])),
        (Filter::is_not_null("tags"), json!(["a", "c", "d", "e"])),
        (Filter::contains("tags", "x"), json!(["a", "c"])),
        (Filter::contains_any("tags", json!([null])), json!(["a"])),
        (
            Filter::contains_any("tags", json!([null, "x"])),
            json!(["a", "c"]),
        ),
        (
            Filter::contains_all("tags", json!([null, "x"])),
            json!(["a"]),
        ),
        (
            Filter::contains_all("tags", json!([])),
            json!(["a", "c", "d", "e"]),
        ),
        (Filter::eq("tags", json!(["x"])), json!(["c"])),
        (
            Filter::ne("tags", json!(["x"])),
            json!(["a", "b", "d", "e"]),
        ),
        (not(Filter::contains("tags", "x")), json!(["b", "d", "e"])),
    ] {
        let found = found(&table, filter.clone()).await;
        assert_eq!(json!(found), expected, "{filter:?}");
    }
}

#[tokio::test]
async fn a_list_has_the_order_that_the_program_wants() {
    let (_fake, table) = collection().await;
    let records = [("b", 1), ("a", 2), ("c", 2)];
    let records = records.map(|(id, number)| record(id, json!({ "number": number })));
    table.upsert_with(&records, &keep()).await.unwrap();
    let list = List::new().order_by("id", Order::Descending);
    let found = table.list(list).await.unwrap();
    let ids: Vec<_> = found.iter().map(|record| &record["id"]).collect();
    assert_eq!(ids, ["c", "b", "a"]);
    // The key decides between equal values.
    let list = List::new().order_by("number", Order::Descending).top(2);
    let found = table.list(list).await.unwrap();
    let ids: Vec<_> = found.iter().map(|record| &record["id"]).collect();
    assert_eq!(ids, ["a", "c"]);
    let list = List::new().order_by("tags", Order::Ascending);
    let error = table.list(list).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
}

#[tokio::test]
async fn a_name_that_the_service_does_not_take_is_refused() {
    let fake = Fake::new().await;
    let store = DocumentDbStore::new(fake.database().await);
    let none = JsonMap::new();
    let long = "x".repeat(256);
    for name in ["", "a$b", "a\0b", "system.users", &long] {
        let exists = store.collection_exists(name, &none).await;
        assert_eq!(exists.unwrap_err().kind(), ErrorKind::InvalidValue);
    }
    assert_eq!(fake.seen().len(), 0);
}

#[tokio::test]
async fn an_error_does_not_have_the_words_of_the_service() {
    let (fake, table) = collection().await;
    fake.trouble("update", Trouble::Refuse(16500, "RequestRateTooLarge"));
    let records = [record("one", json!({}))];
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    let text = format!("{error} {error:?}");
    assert!(text.contains("16500 (RequestRateTooLarge)"), "{text}");
    assert!(!text.contains("the words of the server"), "{text}");
}
