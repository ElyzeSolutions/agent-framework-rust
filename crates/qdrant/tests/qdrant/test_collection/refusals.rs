//! What the store refuses before it sends something.

use agent_framework_types::{Error, ErrorKind, JsonMap};
use agent_framework_vectors::testing::{Answer, FakeService};
use agent_framework_vectors::{
    Definition, Element, Field, FieldType, Filter, GetOptions, IndexKind, List, Metric, Order,
    Search, Vector,
};
use serde_json::{Value, json};

use crate::support::{find, open, prepared, record, result, status, unused, write};

fn is_mistake(error: &Error) -> bool {
    matches!(
        error.kind(),
        ErrorKind::InvalidValue | ErrorKind::InvalidType
    )
}

#[tokio::test]
async fn test_invalid_keys_reject_whole_batch() {
    let (service, table) = unused();
    for key in [
        json!(-1),
        json!(1_u64 << 63),
        json!(true),
        json!(false),
        json!(1.0),
        json!("arbitrary"),
        json!("123"),
        json!(null),
    ] {
        let mut wrong = record(1, json!({}));
        wrong.insert("id".to_owned(), key.clone());
        let error = write(&table, &[record(1, json!({})), wrong])
            .await
            .unwrap_err();
        assert!(is_mistake(&error), "{key}: {error:?}");
    }
    // The compiler refuses the other types here.
    let wrong = [table.get([-1]).await.map(drop), table.delete([-1]).await];
    for error in wrong.map(Result::unwrap_err) {
        assert!(is_mistake(&error));
    }
    for error in [
        table.get(["123"]).await.map(drop),
        table.delete(["123"]).await,
    ] {
        assert!(is_mistake(&error.unwrap_err()));
    }
    assert!(service.seen().is_empty());
}

/// JSON has no `nan` and no `inf`: they become null, which is not a number.
#[tokio::test]
async fn test_invalid_dense_vectors_before_dispatch() {
    let (service, table) = unused();
    for vector in [
        json!([1, 2]),
        json!([null, 0, 0]),
        json!([true, 0, 0]),
        json!("abc"),
        json!({"indices": [0]}),
    ] {
        let records = [
            record(1, json!({})),
            record(2, json!({"embedding": vector})),
        ];
        let error = write(&table, &records).await.unwrap_err();
        assert!(is_mistake(&error), "{vector}: {error:?}");
    }
    for vector in [
        Vector::from([1.0_f32, 2.0]),
        Vector::from([f32::NAN, 0.0, 0.0]),
        Vector::from([f32::INFINITY, 0.0, 0.0]),
        Vector::source("abc"),
    ] {
        let error = find(&table, Search::vector(vector)).await.unwrap_err();
        assert!(is_mistake(&error), "{error:?}");
    }
    assert!(service.seen().is_empty());
}

#[test]
fn test_integer_vector_declarations_rejected_before_io() {
    for element in [
        Element::Int8,
        Element::Int16,
        Element::Int32,
        Element::Int64,
        Element::Uint8,
        Element::Uint16,
        Element::Uint32,
        Element::Uint64,
    ] {
        let service = FakeService::unused();
        let vector = Field::vector("v", 2).element(element);
        let fields = [Field::key("id", FieldType::Integer), vector];
        let opened = open(&service, "test", Definition::new(fields).unwrap());
        let kind = opened.err().unwrap().kind();
        assert!(matches!(
            kind,
            ErrorKind::Unsupported | ErrorKind::InvalidValue
        ));
    }
}

/// JSON has no bytes and no infinite number, so only the big number is left.
#[tokio::test]
async fn test_nested_tuple_validation_rejects_batch_before_write() {
    let (service, table) = unused();
    let wrong = record(2, json!({"tags": ["valid", [1_u64 << 63]]}));
    let error = write(&table, &[record(1, json!({})), wrong])
        .await
        .unwrap_err();
    assert!(is_mistake(&error));
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn test_failed_and_partial_batches() {
    let completed = || result(json!({"status": "completed", "operation_id": 1}));
    let acknowledged = result(json!({"status": "acknowledged", "operation_id": 1}));
    let (_service, table) = prepared(vec![acknowledged]);
    let error = write(&table, &[record(1, json!({}))]).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidResponse);
    assert!(error.to_string().contains("did not complete"));

    let failure = Answer::Json(500, json!({"status": {"error": "server batch failure"}}));
    let (service, table) = prepared(vec![completed(), failure]);
    let records: Vec<_> = (0..300).map(|id| record(id, json!({}))).collect();
    let error = write(&table, &records).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Integration);
    assert_eq!(status(&error), Some(500));
    // The program knows what is there.
    assert!(error.to_string().contains("256 of 300"), "{error}");
    let seen = service.seen();
    assert_eq!(seen.len(), 2);
    assert!(seen.iter().all(|seen| seen.param("wait") == Some("true")));
}

#[tokio::test]
async fn test_ordering_rejected_before_io() {
    let (service, table) = unused();
    for skip in [0, 1_000_000] {
        let list = List::new().order_by("number", Order::Ascending);
        let error = table.list(list.skip(skip).top(600)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(error.to_string().contains("Omit order_by"));
    }
    assert!(service.seen().is_empty());
}

/// The numbers are the biggest ones that this framework can hold.
#[tokio::test]
async fn test_oversized_numeric_inputs_raise_validation_errors() {
    for value in [f64::MAX, -f64::MAX] {
        let (service, table) = unused();
        let search = || Search::vector([1.0, 0.0, 0.0]);
        let wrong = record(2, json!({"embedding": [value, 0, 0]}));
        let upsert = write(&table, &[record(1, json!({})), wrong]).await;
        let list = |filter| table.list(List::new().filter(filter));
        let range = Filter::between("integer", 0.0, value);
        for (operation, error) in [
            ("upsert", upsert.err()),
            (
                "search",
                find(&table, Search::vector([value, 0.0, 0.0])).await.err(),
            ),
            ("range_get", list(Filter::gte("integer", value)).await.err()),
            (
                "range_search",
                find(&table, search().filter(range)).await.err(),
            ),
            ("equality", list(Filter::eq("number", value)).await.err()),
            (
                "contains",
                list(Filter::contains("tags", value)).await.err(),
            ),
            (
                "threshold",
                find(&table, search().score_threshold(value * 2.0))
                    .await
                    .err(),
            ),
        ] {
            let error = error.unwrap_or_else(|| panic!("{operation} {value} is no error"));
            assert!(is_mistake(&error), "{operation}: {error:?}");
        }
        assert!(service.seen().is_empty());
    }
}

#[tokio::test]
async fn test_unsupported_options_and_schema() {
    let (service, table) = unused();
    let error = find(&table, Search::text("query").hybrid())
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Unsupported);
    let error = find(&table, Search::text("query")).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.to_string().contains("dense vector"));
    let options = GetOptions::new().provider_option("with_payload", false);
    let error = table.get_with([1], &options).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    for fields in [
        &["number"][..],
        &["number", "integer"],
        &["text"],
        &["integer"],
    ] {
        let list = fields.iter().fold(List::new(), |list, field| {
            list.order_by(*field, Order::Ascending)
        });
        let error = table.list(list).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Unsupported);
    }
    let search = Search::vector([1.0, 0.0, 0.0]).score_threshold(f64::NAN);
    let error = find(&table, search).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(service.seen().is_empty());
}

#[test]
fn test_unsupported_vector_definitions() {
    let vector = || Field::vector("v", 3);
    for vector in [
        vector().metric(Metric::CosineDistance),
        vector().metric(Metric::EuclideanSquaredDistance),
        vector().metric(Metric::NegativeDotProduct),
        vector().metric(Metric::Hamming),
        vector().index(IndexKind::IvfFlat),
        vector().element(Element::Other("bytes".to_owned())),
        vector().provider_option("qdrant.fusion", true),
    ] {
        let fields = [Field::key("id", FieldType::Integer), vector.clone()];
        let opened = open(
            &FakeService::unused(),
            "test",
            Definition::new(fields).unwrap(),
        );
        assert!(opened.is_err(), "{vector:?}");
    }
}

#[tokio::test]
async fn test_payload_validation_before_any_write() {
    let (service, table) = unused();
    for (field, value) in [
        ("integer", json!(1_u64 << 63)),
        ("integer", json!(true)),
        ("number", json!("nan")),
        ("flag", json!(1)),
        ("tags", json!("not an array")),
        ("text", json!([98, 105])),
    ] {
        let wrong = record(
            2,
            Value::Object(JsonMap::from_iter([(field.to_owned(), value)])),
        );
        let error = write(&table, &[record(1, json!({})), wrong])
            .await
            .unwrap_err();
        assert!(is_mistake(&error), "{field}: {error:?}");
    }
    assert!(service.seen().is_empty());
}

#[test]
fn test_invalid_data_and_key_schema() {
    let text = || Field::data("text", FieldType::Text);
    let index = "qdrant.payload_index";
    for field in [
        Field::key("id", FieldType::Integer).auto_generated(),
        text().full_text_indexed(),
        text().stored_as("nested.path"),
        Field::data("text", FieldType::Json).indexed(),
        text().provider_option(index, "integer"),
        text().provider_option(index, "text"),
        text().provider_option("qdrant.unknown", "keyword"),
    ] {
        let mut fields = vec![field.clone()];
        if !field.is_key() {
            fields.insert(0, Field::key("id", FieldType::Integer));
        }
        let opened = Definition::new(fields)
            .and_then(|definition| open(&FakeService::unused(), "test", definition));
        assert!(opened.is_err(), "{field:?}");
    }
}

#[tokio::test]
async fn test_read_request_native_options() {
    let (service, table) = prepared(vec![result(json!({"points": []}))]);
    let params = json!({"exact": true});
    let search = Search::vector([1.0, 0.0, 0.0])
        .top(7)
        .skip(3)
        .score_threshold(-0.5)
        .include_vectors()
        .filter(Filter::eq("integer", 1))
        .provider_option("search_params", params.clone())
        .provider_option("timeout", 10);
    find(&table, search).await.unwrap();
    let seen = service.seen().remove(0);
    assert_eq!(seen.line(), "POST collections/test/points/query");
    assert_eq!(seen.param("timeout"), Some("10"));
    // The server gives only what is better than its threshold, so it gets the number just below. Python loses the matches with -0.5.
    let expected = json!({
        "query": [1.0, 0.0, 0.0],
        "using": "dense_text",
        "limit": 7,
        "offset": 3,
        "score_threshold": (-0.5_f32).next_down(),
        "with_payload": true,
        "with_vector": true,
        "params": params,
        "filter": {"must": [{"key": "integer", "match": {"value": 1}}]},
    });
    assert_eq!(seen.body, expected);
}
