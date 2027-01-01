//! What the tests of Python do not check.

use agent_framework_azure_ai_search::{IndexOptions, SearchConnection};
use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::store::VectorStore;
use agent_framework_vectors::testing::{Answer, FakeService};
use agent_framework_vectors::{Collection, Definition, Field, FieldType, List, Order};
use serde_json::{Value, json};

use crate::support::server::server;
use crate::support::{
    OPTIONS, Person, definition, find, keep, log, open, record, rows, store, stored, vector,
    vector_options, version, written,
};

#[tokio::test]
async fn a_list_has_the_order_of_the_service() {
    let table = open(&store(&server()), definition()).unwrap();
    table.ensure_exists().await.unwrap();
    let records = [("a", json!(2)), ("b", Value::Null), ("c", json!(1))];
    let records = records.map(|(key, price)| record(key, json!({ "price": price })));
    table.upsert_with(&records, &keep()).await.unwrap();
    for (order, expected) in [
        (Order::Ascending, ["b", "c", "a"]),
        (Order::Descending, ["a", "c", "b"]),
    ] {
        let list = List::new().order_by("price", order);
        let found = table.list(list).await.unwrap();
        let keys: Vec<_> = found.iter().map(|record| record["key"].clone()).collect();
        assert_eq!(keys, expected);
    }
}

/// The service gives at most 1000 documents in one answer.
#[tokio::test]
async fn a_long_list_comes_in_pages() {
    let service = server();
    let table = open(&store(&service), definition()).unwrap();
    table.ensure_exists().await.unwrap();
    let records = (0..2100).map(|index| record(&format!("{index:05}"), json!({})));
    let records: Vec<_> = records.collect();
    table.upsert_with(&records, &keep()).await.unwrap();
    service.forget();
    let list = List::new().top(2050).skip(10);
    let found = table.list(list).await.unwrap();
    assert_eq!(found.len(), 2050);
    assert_eq!(found[2049]["key"], "02059");
    assert_eq!(service.seen().len(), 3);
}

#[tokio::test]
async fn a_service_that_repeats_a_page_does_not_hold_the_reader() {
    let service = FakeService::new(|seen| {
        let answer = json!({ "value": [stored("one")], "@search.nextPageParameters": seen.body });
        Answer::Json(200, answer)
    });
    let table = open(&store(&service), definition()).unwrap();
    let error = table.list(List::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test]
async fn names_whose_pages_go_in_a_circle_are_an_error() {
    let page = |next: &str| {
        let next = format!("https://search.example/indexes?continuationToken={next}");
        Answer::Json(200, json!({ "value": [], "@odata.nextLink": next }))
    };
    let service = FakeService::in_order(["a", "b", "a", "b"].map(page).to_vec());
    let names = store(&service).list_collections(&JsonMap::new()).await;
    let error = names.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert_eq!(service.seen().len(), 3);
}

/// Two pages that name each other would never end.
#[tokio::test]
async fn pages_in_a_circle_are_an_error() {
    let service = FakeService::new(|seen| {
        let next = if seen.body["skip"] == 1 { 2 } else { 1 };
        let mut body = seen.body.clone();
        body["skip"] = next.into();
        let answer = json!({ "value": [stored("one")], "@search.nextPageParameters": body });
        Answer::Json(200, answer)
    });
    let table = open(&store(&service), definition()).unwrap();
    let error = table.list(List::new()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(service.seen().len() <= 3);
}

/// The fields of the example in the README.
#[test]
fn the_example_opens() {
    let readme = include_str!("../../README.md");
    assert!(readme.contains("Field::key(\"id\", FieldType::Text)"));
    let definition = Definition::new([
        Field::key("id", FieldType::Text),
        Field::data("text", FieldType::Text),
        Field::vector("vector", 1536),
    ]);
    let store = store(&FakeService::unused());
    Collection::<Value>::open(&store, "notes", definition.unwrap()).unwrap();
}

#[tokio::test(start_paused = true)]
async fn a_busy_service_gets_the_request_again() {
    let mut answers = vec![Answer::Busy(503, 2), Answer::Busy(429, 1)].into_iter();
    let service = FakeService::new(move |_| answers.next().unwrap_or_else(|| rows(&[])));
    let table = open(&store(&service), definition()).unwrap();
    assert_eq!(table.list(List::new()).await.unwrap().len(), 0);
    assert_eq!(service.seen().len(), 3);
}

#[tokio::test]
async fn an_error_says_how_many_records_are_written() {
    let mut is_first = true;
    let service = FakeService::new(move |seen| {
        if std::mem::take(&mut is_first) {
            return written(seen);
        }
        Answer::Json(400, json!({ "error": { "message": "a private text" } }))
    });
    let table = open(&store(&service), definition()).unwrap();
    let records = (0..1001).map(|index| record(&index.to_string(), json!({})));
    let records: Vec<_> = records.collect();
    let error = table.upsert_with(&records, &keep()).await.unwrap_err();
    assert!(error.message().contains("1000 of 1001"), "{error}");
    assert!(!log(&error).contains("a private text"));
}

#[tokio::test]
async fn a_name_cannot_leave_its_place_in_the_path() {
    let service = FakeService::unused();
    let store = store(&service);
    for name in [
        "",
        "a')/docs('b",
        "../x",
        "a b",
        "a?b",
        "a%27",
        "\u{e9}",
        &"x".repeat(129),
    ] {
        let opened: Result<Collection<JsonMap>, _> = Collection::open(&store, name, definition());
        let errors = [
            opened.map(drop),
            store.delete_alias(name).await,
            store.create_or_update_alias("live", name).await,
            store.delete_collection(name, &JsonMap::new()).await,
            store.index_definition(name, &definition()).map(drop),
        ];
        for error in errors {
            assert_eq!(error.unwrap_err().kind(), ErrorKind::InvalidValue);
        }
    }
    assert!(service.seen().is_empty());
}

#[test]
fn a_wrong_option_is_an_error() {
    let service = FakeService::unused();
    for options in [
        json!({ "sortabel": true }),
        json!({ "sortable": "yes" }),
        json!("sortable"),
    ] {
        let error = open(&store(&service), vector_options(options).unwrap());
        assert_eq!(error.map(drop).unwrap_err().kind(), ErrorKind::InvalidValue);
    }
    for (name, value) in [("name", "x"), ("fields", "x"), ("semantik", "x")] {
        let options = IndexOptions::new().part(name, value);
        let store = store(&service).with_index_options(options);
        let error = open(&store, definition()).map(drop).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{name}");
    }
    let flat = Field::vector("vector", 3).provider_option(format!("{OPTIONS}.stored"), true);
    let key = Field::key("key", FieldType::Text);
    let definition = Definition::new([key, flat]).unwrap();
    let error = open(&store(&service), definition).map(drop).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
}

/// A token of a person must not come into a log.
#[tokio::test]
async fn a_token_is_not_in_an_error() {
    let service = FakeService::new(|_| Answer::Json(403, json!({ "error": "no" })));
    let connection = SearchConnection::over(service).api_version(version("2026-08-01-preview"));
    let person = Person::new("secret-token");
    let connection = connection.for_person(person.clone());
    assert!(!format!("{connection:?}").contains("secret-token"));
    let store = agent_framework_azure_ai_search::AzureSearchStore::new(connection);
    let table = open(&store, definition()).unwrap();
    let error = find(&table, vector()).await.unwrap_err();
    assert!(!log(&error).contains("secret-token"));
    person.change("secret-token\r\nx: y");
    let error = find(&table, vector()).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(!log(&error).contains("secret-token"));
}
