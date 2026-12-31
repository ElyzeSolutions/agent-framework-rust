//! Mistakes that the store finds before it sends a request.

use agent_framework_types::{ErrorKind, Result};
use agent_framework_vectors::{Definition, List, Order, Search, Vector};
use serde_json::{Value, json};

use crate::support::{
    Embedder, NONE, Person, Table, collection, definition, find, keep, open, preview, record,
    service, store, vector, vector_options,
};
use agent_framework_azure_ai_search::AzureSearchStore;
use agent_framework_vectors::{Generate, UpsertOptions};

#[tokio::test]
async fn test_empty_batches_do_not_call_sdk() {
    let (service, table) = collection();
    let keys = table.upsert_with(&NONE, &keep()).await.unwrap();
    assert_eq!(keys.len(), 0);
    table.delete(Vec::<&str>::new()).await.unwrap();
    let listed = table.list(List::new().top(0)).await.unwrap_err();
    let found = table.search(vector().top(0)).await.unwrap_err();
    for error in [listed, found] {
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains("greater than zero"), "{error}");
    }
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_invalid_late_key_rejected_before_batch_io() {
    let long = "x".repeat(1025);
    for key in [
        "",
        "a') or true or ('b",
        "a/b",
        "a b",
        "\u{e9}",
        "_first",
        &long,
    ] {
        let (service, table) = collection();
        let mut keys: Vec<_> = (0..1001).map(|index| index.to_string()).collect();
        keys.push(key.to_owned());
        let records: Vec<_> = keys.iter().map(|key| record(key, json!({}))).collect();
        let written = table.upsert_with(&records, &keep()).await.map(drop);
        let read = table.get(keys.clone()).await.map(drop);
        for result in [written, read, table.delete(keys).await] {
            let error = result.unwrap_err();
            assert_eq!(error.kind(), ErrorKind::InvalidValue);
            assert!(error.message().contains("1-1024 ASCII"), "{error}");
        }
        assert!(service.seen().is_empty());
    }
}

#[tokio::test]
async fn test_unsupported_write_representation_no_side_effects() {
    for wrong in [
        json!([1, 2]),
        json!("source text"),
        json!("\u{1}\u{2}"),
        json!({ "indices": [1], "values": [0.5] }),
    ] {
        let (service, table) = collection();
        let records = [
            record("valid", json!({})),
            record("invalid", json!({ "vector": wrong })),
        ];
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        let kind = error.kind();
        assert!(
            matches!(kind, ErrorKind::InvalidValue | ErrorKind::InvalidType),
            "{error}"
        );
        assert!(service.seen().is_empty());
    }
}

/// JSON has no number that is not finite: a record gets null in its place. A whole float such as `1.0` is a whole number in Rust.
#[tokio::test]
async fn test_invalid_late_vector_element_preflight() {
    for (edm, wrong) in [
        ("Collection(Edm.Single)", json!(true)),
        ("Collection(Edm.Single)", json!("bad")),
        ("Collection(Edm.Single)", json!(null)),
        ("Collection(Edm.Single)", json!(f64::NAN)),
        ("Collection(Edm.Single)", json!(f64::INFINITY)),
        ("Collection(Edm.Single)", json!(3.5e38)),
        ("Collection(Edm.Single)", json!(-1e100)),
        ("Collection(Edm.Half)", json!(65505.0)),
        ("Collection(Edm.Half)", json!(-65505.0)),
        ("Collection(Edm.Int16)", json!(32768)),
        ("Collection(Edm.Int16)", json!(-32769)),
        ("Collection(Edm.Int16)", json!(1.5)),
        ("Collection(Edm.SByte)", json!(128)),
        ("Collection(Edm.SByte)", json!(-129)),
        ("Collection(Edm.SByte)", json!(true)),
    ] {
        let service = service();
        let definition = vector_options(json!({ "type": edm })).unwrap();
        let table = open(&store(&service), definition).unwrap();
        let records = (0..1001).map(|index| record(&index.to_string(), json!({})));
        let mut records: Vec<_> = records.collect();
        records.push(record("bad", json!({ "vector": [wrong, 0, 0] })));
        let error = table.upsert_with(&records, &keep()).await.unwrap_err();
        assert!(error.message().contains("vector"), "{edm} {wrong}: {error}");
        assert!(service.seen().is_empty());
    }
}

#[tokio::test]
async fn test_secondary_vector_elements_validated() {
    let (service, table) = collection();
    let table = table.with_embedder(Embedder::new(&[f32::NAN, 0.0, 0.0]));
    let records = ["one", "bad"].map(|key| record(key, json!({ "other": "a text" })));
    let only = Generate::Only(vec!["other".to_owned()]);
    let options = UpsertOptions::new().generate(only);
    let error = table.upsert_with(&records, &options).await.unwrap_err();
    assert!(error.message().contains("finite"), "{error}");
    assert!(service.seen().is_empty());
}

fn with_person(
    definition: Definition,
) -> (agent_framework_vectors::testing::FakeService, Person, Table) {
    let service = service();
    let person = Person::new("token");
    let store = AzureSearchStore::new(preview(&service).for_person(person.clone()));
    let table = open(&store, definition).unwrap();
    (service, person, table)
}

/// The compiler refuses a text or null in a vector of numbers. A vector from outside can still have them.
#[tokio::test]
async fn test_invalid_query_vector_before_identity() {
    let numbers = [f32::NAN, f32::INFINITY].map(|wrong| Vector::from([wrong, 0.0, 0.0]));
    let wide = [3.5e38, -1e100].map(|wrong| Vector::from([wrong, 0.0, 0.0]));
    let others = [json!(true), json!("bad"), Value::Null];
    let others = others.map(|wrong| Vector::Other(json!([wrong, 0, 0])));
    for wrong in numbers.into_iter().chain(wide).chain(others) {
        let (service, person, table) = with_person(definition());
        let search = Search::vector(wrong.clone());
        let error = find(&table, search).await.unwrap_err();
        let kind = error.kind();
        assert!(
            matches!(kind, ErrorKind::InvalidValue | ErrorKind::InvalidType),
            "{wrong:?}: {error}"
        );
        assert!(error.message().contains("ector"), "{error}");
        assert!(service.seen().is_empty());
        assert_eq!(person.asked(), 0);
    }
}

#[tokio::test]
async fn test_generated_vector_elements_validated() {
    let (service, table) = collection();
    let table = table.with_embedder(Embedder::new(&[f32::INFINITY, 0.0, 0.0]));
    let only = Generate::Only(vec!["vector".to_owned()]);
    let options = UpsertOptions::new().generate(only);
    let source = record("one", json!({ "vector": "source" }));
    let written = table.upsert_with(&[source], &options).await.map(drop);
    let found = find(&table, Search::text("source")).await.map(drop);
    for result in [written, found] {
        let error = result.unwrap_err();
        assert!(error.message().contains("finite"), "{error}");
    }
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_query_dimension_mismatch_before_dispatch() {
    let (service, table) = collection();
    let search = Search::vector([1.0_f32, 2.0]).vector_field("vector");
    let error = find(&table, search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("dimensions"), "{error}");
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_invalid_search_options_fail_closed() {
    for (name, value) in [
        ("filter", json!("true")),
        ("vector_queries", json!([])),
        ("filter_override", json!("true")),
        ("enable_elevated_read", json!(true)),
        ("top", json!(100)),
        ("weight", json!(0)),
        ("oversampling", json!(0.5)),
        ("k_nearest_neighbors", json!(1)),
        ("vector_filter_mode", json!("unknown")),
    ] {
        let (service, table) = collection();
        let search = vector().top(3).provider_option(name, value);
        let error = find(&table, search).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue, "{name}");
        assert!(service.seen().is_empty());
    }
}

/// Reading by keys has no `skip` in Rust, so the compiler refuses the first case of Python.
#[tokio::test]
async fn test_key_get_rejects_order_and_invalid_paging() {
    let (service, table) = collection();
    let list = async |list: List| -> Result<()> { table.list(list).await.map(drop) };
    let up = Order::Ascending;
    for (result, expected) in [
        (list(List::new().skip(100_001)).await, "skip cannot"),
        (list(List::new().order_by("body", up)).await, "sortable"),
        (list(List::new().order_by("missing", up)).await, "missing"),
        (
            find(&table, vector().top(10_001)).await.map(drop),
            "result window",
        ),
    ] {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        assert!(error.message().contains(expected), "{error}");
    }
    assert!(service.seen().is_empty());
}
