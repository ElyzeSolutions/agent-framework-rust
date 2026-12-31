//! Filters.

use agent_framework_types::ErrorKind;
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{Field, FieldType, Filter, FilterValue, Operator, Param, ParamType};
use serde_json::{Value, json};

use super::{collection_of, documents, found, id_of, listed, one, query, scored, two, write_json};
use crate::support::{FakeEmbedder, assert_error, object};

#[tokio::test]
async fn test_in_memory_filter_operators() {
    let collection = documents(&[one(), two()]).await;
    let cases = [
        (Filter::eq("category", "travel"), vec!["one"]),
        (Filter::ne("category", "travel"), vec!["two"]),
        (Filter::gt("rating", 4), vec!["one"]),
        (Filter::gte("rating", 5), vec!["one"]),
        (Filter::lt("rating", 4), vec!["two"]),
        (Filter::lte("rating", 3), vec!["two"]),
        (Filter::between("rating", 4, 5), vec!["one"]),
        (Filter::is_in("category", ["travel"]), vec!["one"]),
        (Filter::not_in("category", ["travel"]), vec!["two"]),
        (Filter::is_null("optional"), vec!["two"]),
        (Filter::is_not_null("optional"), vec!["one"]),
        (Filter::exists("optional"), vec!["one", "two"]),
        (Filter::starts_with("optional", "feat"), vec!["one"]),
        (Filter::contains("tags", "pool"), vec!["one"]),
        (
            Filter::contains_any("tags", ["pool", "missing"]),
            vec!["one"],
        ),
        (Filter::contains_all("tags", ["wifi", "pool"]), vec!["one"]),
        (Filter::starts_with("text", "Luxury"), vec!["one"]),
        (Filter::ends_with("text", "hostel"), vec!["two"]),
        (Filter::contains_text("text", "hotel"), vec!["one"]),
        (Filter::eq("rating", true), vec![]),
        (Filter::is_in("rating", [true]), vec![]),
        (!Filter::eq("category", "travel"), vec!["two"]),
    ];
    for (filter, expected) in cases {
        let ids = found(&collection, filter.clone()).await.unwrap();
        assert_eq!(ids, expected, "{filter:?}");
    }
}

#[tokio::test]
async fn test_in_memory_filters_distinguish_nested_booleans_from_numbers() {
    let fields = [
        Field::data("value", FieldType::Json),
        Field::vector("vector", 2),
    ];
    let collection = collection_of(fields).await;
    let record = |id: &str, value: Value| json!({"id": id, "value": value, "vector": [1.0, 0.0]});
    let records = [
        record("integer", json!([[1]])),
        record("float", json!([[1.0]])),
        record("boolean", json!([[true]])),
        record("zero", json!([[0]])),
    ];
    write_json(&collection, records).await;
    let numbers = ["integer", "float"];
    let cases = [
        (Filter::eq("value", json!([[1]])), &numbers[..]),
        (Filter::eq("value", json!([[true]])), &["boolean"]),
        (Filter::ne("value", json!([[1]])), &["boolean", "zero"]),
        (
            Filter::ne("value", json!([[true]])),
            &["integer", "float", "zero"],
        ),
        (Filter::is_in("value", json!([[[1]]])), &numbers),
        (Filter::is_in("value", json!([[[true]]])), &["boolean"]),
        (
            Filter::not_in("value", json!([[[1]]])),
            &["boolean", "zero"],
        ),
        (
            Filter::not_in("value", json!([[[true]]])),
            &["integer", "float", "zero"],
        ),
        (Filter::contains("value", json!([1])), &numbers),
        (Filter::contains("value", json!([true])), &["boolean"]),
        (Filter::contains_any("value", json!([[1]])), &numbers),
        (Filter::contains_any("value", json!([[true]])), &["boolean"]),
        (Filter::contains_all("value", json!([[1]])), &numbers),
        (Filter::contains_all("value", json!([[true]])), &["boolean"]),
    ];
    for (filter, expected) in cases {
        let ids = listed(&collection, filter.clone()).await.unwrap();
        assert_eq!(ids, expected, "{filter:?}");
        let ids = scored(&collection, query().filter(filter.clone()).top(10)).await;
        let ids: Vec<_> = ids.unwrap().into_iter().map(|(id, _)| id).collect();
        assert_eq!(ids, expected, "{filter:?}");
    }
}

#[tokio::test]
async fn test_in_memory_filter_groups_use_explicit_and_or_semantics() {
    let collection = documents(&[one(), two()]).await;
    let scope = || Filter::eq("category", "travel");
    let of_model = || Filter::eq("id", "two");
    let both = found(&collection, scope().and(of_model())).await.unwrap();
    assert_eq!(both, [""; 0]);
    let one_of = found(&collection, scope().or(of_model())).await.unwrap();
    assert_eq!(one_of, ["one", "two"]);
}

fn query_embedder() -> FakeEmbedder {
    FakeEmbedder::with(|inputs| Ok(inputs.iter().map(|_| [1.0_f32, 0.0]).collect()))
}

#[tokio::test]
async fn test_in_memory_search_tool_resolves_params_without_weakening_fixed_filter() {
    let collection = documents(&[one(), two()]).await;
    let collection = collection.with_embedder(query_embedder());
    let record_id = Param::new("record_id", ParamType::Text);
    let filter = Filter::eq("category", "travel").and(Filter::eq("id", record_id));
    let tool = SearchTool::new(collection).filter(filter).build().unwrap();
    let cases = [
        (json!({"query": "hotel", "record_id": "one"}), 1),
        (json!({"query": "hotel", "record_id": "two"}), 0),
        (json!({"query": "hotel"}), 1),
    ];
    for (arguments, count) in cases {
        let answer = tool.invoke(object(arguments.clone()), <_>::default()).await;
        let answer = answer.unwrap();
        // The model reads an empty list as text.
        let is_empty = answer == [agent_framework_types::Content::text("[]")];
        assert_eq!(answer.len() - usize::from(is_empty), count, "{arguments}");
    }
}

#[tokio::test]
async fn test_in_memory_search_tool_omits_null_text_condition_in_and_group() {
    let fields = [
        Field::data("description", FieldType::Text),
        Field::data("rating", FieldType::Integer),
        Field::vector("vector", 2),
    ];
    let collection = collection_of(fields).await;
    let collection = collection.with_embedder(query_embedder());
    let record = |id: &str, rating: i64, description: Value| json!({"id": id, "rating": rating, "description": description, "vector": [1.0, 0.0]});
    let records = [
        record("text", 5, json!("Pool hotel")),
        record("empty", 5, json!("")),
        record("star", 5, json!("5* hotel")),
        record("null", 5, json!(null)),
        record("low", 3, json!("Pool hotel")),
    ];
    write_json(&collection, records).await;
    let text = Param::new("text", ParamType::Text.or_null())
        .default_value(Value::Null)
        .omit_if_null();
    let filter = Filter::gte("rating", 4).and(Filter::contains_text("description", text));
    let tool = SearchTool::new(collection)
        .top(10)
        .filter(filter)
        .map(|found| id_of(&found.record))
        .build()
        .unwrap();
    let cases = [
        (
            json!({"query": "hotel"}),
            &["text", "empty", "star", "null"][..],
        ),
        (
            json!({"query": "hotel", "text": null}),
            &["text", "empty", "star", "null"],
        ),
        (json!({"query": "hotel", "text": "Pool"}), &["text"]),
        (
            json!({"query": "hotel", "text": ""}),
            &["text", "empty", "star"],
        ),
        (json!({"query": "hotel", "text": "*"}), &["star"]),
    ];
    for (arguments, expected) in cases {
        let answer = tool.invoke(object(arguments.clone()), <_>::default()).await;
        let answer = answer.unwrap();
        let ids: Vec<_> = answer.iter().filter_map(|item| item.as_text()).collect();
        assert_eq!(ids, expected, "{arguments}");
    }
}

#[tokio::test]
async fn test_invalid_string_operand_is_rejected_for_empty_collection() {
    let collection = documents(&[]).await;
    for operator in [
        Operator::StartsWith,
        Operator::EndsWith,
        Operator::ContainsText,
    ] {
        let refused = found(&collection, Filter::new("text", operator, 1)).await;
        assert_error(refused, ErrorKind::InvalidType, "must be a string");
    }
}

/// Python changes any object into JSON before it stores it. In Rust the record is JSON from the start.
#[tokio::test]
async fn test_stored_values_are_normalized_before_filter_comparisons() {
    let fields = [
        Field::data("payload", FieldType::Json),
        Field::vector("vector", 2),
    ];
    let collection = collection_of(fields).await;
    let record = json!({"id": "one", "payload": [{"value": 1}], "vector": [1.0, 0.0]});
    write_json(&collection, [record]).await;
    let read = collection.get(["one"]).await.unwrap();
    assert_eq!(read[0]["payload"], json!([{"value": 1}]));
    for filter in [Filter::eq("payload", [1]), Filter::contains("payload", 1)] {
        assert_eq!(listed(&collection, filter).await.unwrap(), [""; 0]);
    }
}

#[tokio::test]
async fn test_in_memory_rejects_unsafe_or_unsupported_filters() {
    let collection = documents(&[one(), two()]).await;
    let eval = Operator::Provider("python.eval".to_owned());
    let many: FilterValue = (0..65).map(|number| number.to_string()).collect();
    let param = Param::new("category", ParamType::Text);
    let cases = [
        (
            Filter::new("text", eval, "__import__('os').system('echo unsafe')"),
            ErrorKind::Unsupported,
            "python.eval",
        ),
        (
            Filter::eq("text.value", "unsafe"),
            ErrorKind::Unsupported,
            "nested",
        ),
        (
            Filter::is_in("id", many),
            ErrorKind::InvalidValue,
            "more than 64 nodes",
        ),
        (
            Filter::eq("category", param),
            ErrorKind::InvalidValue,
            "must be resolved",
        ),
        (
            Filter::ne("rating", f64::NAN),
            ErrorKind::InvalidValue,
            "must be finite",
        ),
    ];
    for (filter, kind, message) in cases {
        assert_error(found(&collection, filter).await, kind, message);
    }
}

#[tokio::test]
async fn test_in_memory_treats_filter_payloads_only_as_data() {
    let collection = documents(&[one(), two()]).await;
    for payload in [
        "x.__class__.__mro__[-1].__subclasses__()",
        "x.__init__.__globals__",
        "__import__('os').system('echo unsafe')",
        "x.clear()",
        "x['a']['b']()",
    ] {
        let ids = found(&collection, Filter::eq("text", payload)).await;
        assert_eq!(ids.unwrap(), [""; 0]);
    }
}

#[tokio::test]
async fn test_in_memory_contains_rejects_mapping_fields() {
    let fields = [
        Field::data("metadata", FieldType::Json),
        Field::vector("vector", 2),
    ];
    let collection = collection_of(fields).await;
    let record = json!({"id": "one", "metadata": {"wifi": true}, "vector": [1.0, 0.0]});
    write_json(&collection, [record]).await;
    let search = query().filter(Filter::contains("metadata", "wifi"));
    let refused = scored(&collection, search).await;
    assert_error(
        refused,
        ErrorKind::InvalidValue,
        "cannot compare field 'metadata'",
    );
}
