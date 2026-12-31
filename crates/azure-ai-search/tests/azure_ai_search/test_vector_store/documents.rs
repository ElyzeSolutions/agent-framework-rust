//! Writing, reading and deleting.

use agent_framework_types::{ErrorKind, JsonMap};
use agent_framework_vectors::testing::{Answer, FakeService, Seen};
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, Generate, GetOptions, List, Order,
    UpsertOptions,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::support::{
    Embedder, NONE, Table, collection, definition, definition_with, find, keep, last, log, open,
    record, rows, service, store, stored, vector, vector_options, written,
};

const LIMIT: usize = 16 * 1024 * 1024;

fn with_vectors() -> GetOptions {
    GetOptions::new().include_vectors()
}

fn actions(seen: &Seen) -> &Vec<Value> {
    seen.body["value"].as_array().unwrap()
}

async fn write(table: &Table, records: &[JsonMap]) -> Vec<Value> {
    let keys = table.upsert_with(records, &keep()).await.unwrap();
    keys.iter()
        .map(agent_framework_vectors::Key::to_json)
        .collect()
}

#[tokio::test]
async fn test_batch_crud_and_storage_roundtrip() {
    let (service, table) = collection();
    let original = record("one", json!({}));
    assert_eq!(
        write(&table, std::slice::from_ref(&original)).await,
        ["one"]
    );
    let sent = &actions(&service.seen()[0])[0].clone();
    assert_eq!(sent["@search.action"], "upload");
    assert_eq!(sent["embedding"], json!([1.0, 0.0, 0.0]));
    assert_eq!(sent.get("other"), Some(&Value::Null));
    assert_eq!(sent["content"], original["body"]);
    assert_eq!(sent.get("vector"), None);
    let options = with_vectors();
    let found = table.get_with(["one", "absent", "one"], &options).await;
    assert_eq!(found.unwrap(), [original.clone(), original]);
    let count = service.seen().len();
    assert_eq!(table.get(Vec::<&str>::new()).await.unwrap(), NONE);
    assert_eq!(service.seen().len(), count);
    table.delete(["one", "absent"]).await.unwrap();
    let expected = json!([
        { "@search.action": "delete", "doc_id": "one" },
        { "@search.action": "delete", "doc_id": "absent" },
    ]);
    assert_eq!(last(&service)["value"], expected);
}

#[tokio::test]
async fn test_filtered_get_order_and_projection() {
    let (service, table) = collection();
    let list = List::new()
        .filter(Filter::gte("price", 1))
        .top(4)
        .skip(2)
        .order_by("price", Order::Descending);
    let found = table.list(list).await.unwrap();
    assert_eq!(found[0].get("vector"), None);
    let request = last(&service);
    assert_eq!(request["filter"], "price ge 1");
    assert_eq!(request["orderby"], "price desc");
    assert_eq!((&request["top"], &request["skip"]), (&json!(4), &json!(2)));
    assert_eq!(request["select"], "doc_id,content,price,active,tags");
}

#[tokio::test]
async fn test_boolean_order_directions() {
    for (order, expected) in [
        (Order::Ascending, "price asc"),
        (Order::Descending, "price desc"),
    ] {
        let (service, table) = collection();
        let list = List::new().order_by("price", order);
        table.list(list).await.unwrap();
        assert_eq!(last(&service)["orderby"], expected);
    }
}

#[tokio::test]
async fn test_valid_key_boundaries_roundtrip() {
    let long = "x".repeat(1024);
    for key in ["A0-z_=", "-", "=", &long] {
        let document = stored(key);
        let service = FakeService::new(move |seen| {
            if seen.path.ends_with("search.index") {
                written(seen)
            } else {
                rows(std::slice::from_ref(&document))
            }
        });
        let table = open(&store(&service), definition()).unwrap();
        let original = record(key, json!({}));
        assert_eq!(write(&table, std::slice::from_ref(&original)).await, [key]);
        let found = table.get_with([key], &with_vectors()).await.unwrap();
        assert_eq!(found, [original]);
        table.delete([key]).await.unwrap();
        assert_eq!(last(&service)["value"][0]["doc_id"], key);
    }
}

/// A service that answers each write in this way.
#[expect(clippy::needless_pass_by_value, reason = "short calls")]
fn answering(results: Value) -> (FakeService, Table) {
    let service = FakeService::in_order(vec![Answer::Json(207, json!({ "value": results }))]);
    let table = open(&store(&service), definition()).unwrap();
    (service, table)
}

#[tokio::test]
async fn test_partial_batch_failure_is_not_success() {
    let (_service, table) = answering(json!([
        { "key": "one", "status": false, "statusCode": 503, "errorMessage": "sensitive body" },
    ]));
    let records = [record("one", json!({}))];
    let written = table.upsert_with(&records, &keep()).await;
    for result in [written.map(drop), table.delete(["one"]).await] {
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Integration);
        assert!(error.message().contains("not atomic"), "{error}");
        assert!(error.message().contains("503"), "{error}");
        assert!(!log(&error).contains("sensitive body"));
    }
}

#[tokio::test]
async fn test_missing_indexing_result_rejected() {
    let (_service, table) = answering(json!([]));
    let error = table
        .upsert_with(&[record("one", json!({}))], &keep())
        .await;
    let kind = error.unwrap_err().kind();
    assert_eq!(kind, ErrorKind::IntegrationInvalidResponse);
}

#[tokio::test]
async fn test_indexing_results_matched_by_key_not_response_order() {
    let (_service, table) = answering(json!([
        { "key": "two", "status": true, "statusCode": 201 },
        { "key": "one", "status": true, "statusCode": 201 },
    ]));
    let records = ["one", "two"].map(|key| record(key, json!({})));
    assert_eq!(write(&table, &records).await, ["one", "two"]);
}

#[tokio::test]
async fn test_large_batch_multiple_1536_vectors() {
    let service = service();
    let definition = definition_with(1536, |field| field).unwrap();
    let table = open(&store(&service), definition).unwrap();
    let numbers = |modulo: u16| -> Vec<f32> {
        let numbers = (0..1536_u16).map(|index| f32::from(index % modulo));
        numbers.map(|number| number / f32::from(modulo)).collect()
    };
    let (first, second) = (json!(numbers(7)), json!(numbers(11)));
    let records: Vec<_> = (0..1000)
        .map(|index| {
            let vectors = json!({ "vector": first, "other": second });
            record(&index.to_string(), vectors)
        })
        .collect();
    assert_eq!(write(&table, &records).await.len(), 1000);
    let seen = service.seen();
    assert!(seen.len() > 1);
    let mut documents = Vec::new();
    for request in &seen {
        assert!(actions(request).len() <= 1000);
        assert!(request.body.to_string().len() <= LIMIT);
        documents.extend(actions(request));
    }
    assert_eq!(documents.len(), 1000);
    let same = |left: &Value, right: &Value| {
        let numbers =
            |value: &Value| -> Vec<f32> { serde_json::from_value(value.clone()).unwrap() };
        numbers(left) == numbers(right)
    };
    assert_eq!(documents[999]["doc_id"], "999");
    assert!(same(&documents[999]["embedding"], &first));
    assert!(same(&documents[999]["other"], &second));
}

#[tokio::test]
async fn test_service_batch_action_limit() {
    let (service, table) = collection();
    let keys = |count: usize| (0..count).map(|index| index.to_string());
    let records: Vec<_> = keys(1001).map(|key| record(&key, json!({}))).collect();
    assert_eq!(write(&table, &records).await.len(), 1001);
    table.delete(keys(1001).collect::<Vec<_>>()).await.unwrap();
    let sizes: Vec<_> = service
        .seen()
        .iter()
        .map(|seen| actions(seen).len())
        .collect();
    assert_eq!(sizes, [1000, 1, 1000, 1]);
    service.forget();
    table.get(keys(201).collect::<Vec<_>>()).await.unwrap();
    assert_eq!(service.seen().len(), 3);
}

#[tokio::test]
async fn test_valid_vector_edm_boundaries() {
    for (edm, vector) in [
        (
            "Collection(Edm.Single)",
            json!([f64::from(f32::MIN), 0.0, f64::from(f32::MAX)]),
        ),
        ("Collection(Edm.Half)", json!([-65504.0, 0.0, 65504.0])),
        ("Collection(Edm.Int16)", json!([-32768, 0, 32767])),
        ("Collection(Edm.SByte)", json!([-128, 0, 127])),
    ] {
        let service = service();
        let definition = vector_options(json!({ "type": edm })).unwrap();
        let table = open(&store(&service), definition).unwrap();
        let record = record("one", json!({ "vector": vector }));
        assert_eq!(write(&table, &[record]).await, ["one"]);
        assert_eq!(last(&service)["value"][0]["embedding"], vector);
    }
}

#[tokio::test]
async fn test_selected_generation_preserves_other_vectors() {
    let (service, table) = collection();
    let embedder = Embedder::new(&[0.0, 1.0, 0.0]);
    let table = table.with_embedder(embedder.clone());
    let source = record("one", json!({ "vector": "source text" }));
    let only = Generate::Only(vec!["vector".to_owned()]);
    let options = UpsertOptions::new().generate(only);
    let records = [source];
    table.upsert_with(&records, &options).await.unwrap();
    assert_eq!(embedder.asked(), [("source text".to_owned(), Some(3))]);
    let sent = last(&service)["value"][0].clone();
    assert_eq!(sent["embedding"], json!([0.0, 1.0, 0.0]));
    assert_eq!(sent["other"], Value::Null);
    assert_eq!(records[0]["vector"], "source text");
}

#[tokio::test]
async fn test_generate_all_vectors_and_validate_generated_dimensions() {
    let service = service();
    let (first, default) = (
        Embedder::new(&[0.0, 1.0, 0.0]),
        Embedder::new(&[0.0, 0.0, 1.0]),
    );
    let own = first.clone();
    let definition = definition_with(3, |field| field.embedder(own)).unwrap();
    let table = open(&store(&service), definition).unwrap();
    let table = table.with_embedder(default.clone());
    let source = json!({ "vector": "first source", "other": "second source" });
    let records = [record("one", source)];
    let options = UpsertOptions::new();
    table.upsert_with(&records, &options).await.unwrap();
    assert_eq!(first.asked(), [("first source".to_owned(), Some(3))]);
    assert_eq!(default.asked(), [("second source".to_owned(), Some(3))]);
    let sent = last(&service)["value"][0].clone();
    assert_eq!(sent["embedding"], json!([0.0, 1.0, 0.0]));
    assert_eq!(sent["other"], json!([0.0, 0.0, 1.0]));
    first.change(&[1.0, 2.0]);
    let error = table.upsert_with(&records, &options).await.unwrap_err();
    assert!(error.message().contains("dimensions"), "{error}");
    assert_eq!(service.seen().len(), 1);
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Document {
    key: String,
    body: String,
    vector: Option<Vec<f32>>,
}

#[tokio::test]
async fn test_registered_model_decoding() {
    let definition = Definition::new([
        Field::key("key", FieldType::Text).stored_as("doc_id"),
        Field::data("body", FieldType::Text).stored_as("content"),
        Field::vector("vector", 3).stored_as("embedding"),
    ]);
    let store = store(&service());
    let table: Collection<Document> =
        Collection::open(&store, "test", definition.unwrap()).unwrap();
    let expected = Document {
        key: "one".to_owned(),
        body: "quoted 'text'".to_owned(),
        vector: None,
    };
    assert_eq!(table.get(["one"]).await.unwrap(), [expected]);
    let found = table.search(vector().include_vectors()).await.unwrap();
    let found = found.collect().await.unwrap();
    assert_eq!(found[0].record.vector, Some(vec![1.0, 0.0, 0.0]));
}

/// The biggest request has exactly the size that the service takes.
#[tokio::test]
async fn test_sdk_wire_payload_limit_and_late_oversize_preflight() {
    let text = "\u{e9}\u{1f600}\\\"\n";
    let overhead = {
        let (service, table) = collection();
        write(&table, &[record("tail", json!({ "body": text }))]).await;
        last(&service).to_string().len()
    };
    let tail = |more: usize| {
        let filling = "x".repeat(LIMIT - overhead + more);
        record("tail", json!({ "body": format!("{text}{filling}") }))
    };
    let many = |last: JsonMap| {
        let records = (0..1001).map(|index| record(&index.to_string(), json!({})));
        records.chain([last]).collect::<Vec<_>>()
    };
    for (records, sizes) in [(vec![tail(0)], vec![1]), (many(tail(0)), vec![1000, 1, 1])] {
        let (service, table) = collection();
        assert_eq!(write(&table, &records).await.len(), records.len());
        let seen = service.seen();
        let counts: Vec<_> = seen.iter().map(|seen| actions(seen).len()).collect();
        assert_eq!(counts, sizes);
        assert_eq!(last(&service).to_string().len(), LIMIT);
    }
    let (service, table) = collection();
    let error = table.upsert_with(&many(tail(1)), &keep()).await;
    let error = error.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains("16 MiB indexing limit"), "{error}");
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_invalid_results_surface_during_iteration() {
    let mut without_score = stored("one");
    without_score["@search.score"] = json!(null);
    let without_fields = json!({ "doc_id": "one", "@search.score": 1 });
    for (document, expected) in [(without_score, "invalid"), (without_fields, "issing")] {
        let service = FakeService::new(move |_| rows(std::slice::from_ref(&document)));
        let table = open(&store(&service), definition()).unwrap();
        let error = find(&table, vector()).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
        assert!(error.message().contains(expected), "{error}");
    }
}
