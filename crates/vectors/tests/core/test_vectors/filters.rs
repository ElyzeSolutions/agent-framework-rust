//! The rules for a filter.

use agent_framework_types::ErrorKind;
use agent_framework_types::JsonMap;
use agent_framework_vectors::store::{Condition, ProviderValue, Test};
use agent_framework_vectors::tools::SearchTool;
use agent_framework_vectors::{
    Collection, Definition, Field, FieldType, Filter, FilterValue, InMemoryStore, List, Operator,
    Param, ParamType, Search,
};
use serde_json::{Value, json};

use crate::support::{FakeStore, assert_error, object};

/// The rules run when somebody uses the filter.
async fn check(filter: Filter) -> agent_framework_types::Result<Condition> {
    let store = FakeStore::new();
    drop(
        store
            .records()
            .search(Search::text("query").filter(filter))
            .await?,
    );
    Ok(store.last_search().filter.unwrap())
}

async fn assert_refused(filter: Filter, kind: ErrorKind, message: &str) {
    assert_error(check(filter).await, kind, message);
}

fn nested_list(depth: usize) -> Value {
    (0..depth).fold(json!("value"), |value, _| json!([value]))
}

/// Python tests the function. Here a store compares a field that holds any JSON.
#[tokio::test]
async fn test_filter_values_equal_preserves_nested_types() {
    let cases = [
        (json!(true), json!(1), false),
        (json!(false), json!(0), false),
        (json!(true), json!(true), true),
        (json!(1), json!(1.0), true),
        (json!([1]), json!([true]), false),
        (json!([0]), json!([false]), false),
        (json!([[1]]), json!([[true]]), false),
        (json!([[1, [0]]]), json!([[true, [false]]]), false),
        (json!([true, [false]]), json!([true, [false]]), true),
        (json!([1, [0]]), json!([1.0, [0.0]]), true),
        (json!([1, 2]), json!([2, 1]), false),
        (json!([1]), json!([1, 2]), false),
        (json!([]), json!([]), true),
        (json!({"value": [1]}), json!({"value": [true]}), false),
        (json!({"value": [1]}), json!({"value": [1.0]}), true),
        (
            json!({"one": true, "two": false}),
            json!({"two": false, "one": true}),
            true,
        ),
        (json!({"one": true}), json!({"two": true}), false),
        (json!({"value": true}), json!({}), false),
        (json!("1"), json!(1), false),
        (json!("text"), json!("text"), true),
    ];
    let fields = [
        Field::key("id", FieldType::Text),
        Field::data("value", FieldType::Json),
    ];
    let definition = Definition::new(fields).unwrap();
    let collection: Collection<JsonMap> =
        Collection::open(&InMemoryStore::new(), "values", definition).unwrap();
    collection.ensure_exists().await.unwrap();
    for (left, right, expected) in cases {
        for (stored, wanted) in [(&left, &right), (&right, &left)] {
            let record = object(json!({"id": "one", "value": stored}));
            collection.upsert(&[record]).await.unwrap();
            let list = List::new().filter(Filter::eq("value", wanted.clone()));
            let is_equal = !collection.list(list).await.unwrap().is_empty();
            assert_eq!(is_equal, expected, "{stored} and {wanted}");
        }
    }
}

#[tokio::test]
async fn test_filter_model_accepts_namespaced_provider_operators() {
    let condition = check(Filter::new("text", "azure_ai_search.full_text", "query"))
        .await
        .unwrap();
    let Condition::Field(condition) = condition else {
        panic!("the filter has one field");
    };
    assert_eq!(condition.test.operator(), "azure_ai_search.full_text");
    let unnamed = Filter::new("text", "full_text", "query");
    assert_refused(unnamed, ErrorKind::InvalidValue, "namespaced").await;
}

#[tokio::test]
async fn test_filter_model_rejects_invalid_shapes() {
    let wrong = ErrorKind::InvalidValue;
    let missing = Filter::new("text", "eq", FilterValue::None);
    assert_refused(missing, wrong, "requires a value").await;
    let single = Filter::is_in("text", "value");
    assert_refused(single, ErrorKind::InvalidType, "sequence value").await;
    let one_limit = Filter::new("text", "between", [1]);
    assert_refused(one_limit, wrong, "two boundary").await;
    let unsafe_name = Filter::eq("__class__", "unsafe");
    assert_refused(unsafe_name, wrong, "Invalid filter field name").await;
    let param = Param::new("dynamic", ParamType::Text);
    let mixed = Filter::is_in("text", [FilterValue::from("fixed"), param.into()]);
    assert_refused(mixed, wrong, "entire Filter value").await;
}

#[tokio::test]
async fn test_filter_and_param_constructor_boundaries() {
    let wrong = ErrorKind::InvalidValue;
    let text = || Param::new("length", ParamType::Text);
    let params = [
        (Param::new("", ParamType::Text), "cannot be empty"),
        (Param::new("query", ParamType::Text), "reserved"),
        (
            text().required().default_value("value"),
            "required parameter cannot declare a default",
        ),
        // JSON has no infinite number: it becomes null.
        (
            Param::new("minimum", ParamType::Number).minimum(f64::INFINITY),
            "finite number",
        ),
        (
            text().min_length(2).max_length(1),
            "cannot exceed max_length",
        ),
    ];
    for (param, message) in params {
        assert_error(param.check(), wrong, message);
    }
    let with_value = Filter::new("text", "is_null", "value");
    assert_refused(with_value, wrong, "does not accept a value").await;
    assert_refused(Filter::all([]), wrong, "at least one").await;
    assert_refused(Filter::any([]), wrong, "at least one").await;
}

#[tokio::test]
async fn test_filter_resource_validation_boundaries() {
    let wrong = ErrorKind::InvalidValue;
    let hidden = Filter::is_in("text", vec![Param::new("dynamic", ParamType::Text)]);
    assert_refused(hidden, wrong, "entire Filter value").await;
    let many = (0..65).map(|index| Filter::eq("text", index.to_string()));
    assert_refused(Filter::all(many), wrong, "more than 64 nodes").await;

    // An operator of a store can have a filter as its value. Its names belong to the store.
    let inner = Filter::eq("relative_name", "value");
    let condition = check(Filter::new("text", "provider.nested", inner))
        .await
        .unwrap();
    let Condition::Field(condition) = condition else {
        panic!("the filter has one field");
    };
    let Test::Provider { operator, value } = condition.test else {
        panic!("it is an operator of a store");
    };
    assert_eq!(operator, "provider.nested");
    let ProviderValue::Condition(inner) = value else {
        panic!("its value is a filter");
    };
    let Condition::Field(inner) = *inner else {
        panic!("the inner filter has one field");
    };
    assert_eq!(inner.name, "relative_name");
}

#[tokio::test]
async fn test_filter_limits_are_checked_before_snapshot_copy() {
    let deep = (0..1100).fold(Filter::eq("text", "value"), |filter, _| {
        Filter::all([filter])
    });
    let store = FakeStore::new();
    let collection = store.records();
    let (wrong, message) = (ErrorKind::InvalidValue, "depth of 8");
    let listed = collection.list(List::new().filter(deep.clone())).await;
    assert_error(listed, wrong, message);
    assert_refused(deep.clone(), wrong, message).await;
    assert_error(
        SearchTool::new(collection).filter(deep).build(),
        wrong,
        message,
    );
    assert!(store.seen().lists.is_empty());
}

#[tokio::test]
async fn test_filter_group_constructor_bounds_child_copying() {
    let group = |count: usize| Filter::all(vec![Filter::eq("text", "value"); count]);
    assert_refused(group(64), ErrorKind::InvalidValue, "more than 64 nodes").await;
    check(group(63)).await.unwrap();
}

#[tokio::test]
async fn test_filter_value_traversal_stops_at_node_budget_before_copy() {
    let values = Filter::new("text", "provider.values", vec![0; 1_000_000]);
    assert_refused(values, ErrorKind::InvalidValue, "more than 64 nodes").await;
}

#[tokio::test]
async fn test_filter_collection_values_keep_existing_node_budget_and_snapshot_semantics() {
    let filter = |count: i64| {
        let values: FilterValue = (0..count).collect();
        Filter::new("text", "provider.native", values)
    };
    check(filter(63)).await.unwrap();
    assert_refused(filter(64), ErrorKind::InvalidValue, "more than 64 nodes").await;
}

/// A map cannot hold a parameter: its values are JSON.
#[tokio::test]
async fn test_filters_reject_params_in_collection_values_and_mapping_keys() {
    let param = || Param::new("hidden", ParamType::Text);
    let values: [FilterValue; 2] = [vec![param()].into(), vec![vec![param()]].into()];
    for value in values {
        let filter = Filter::new("text", "provider.native", value);
        assert_refused(filter, ErrorKind::InvalidValue, "entire Filter value").await;
    }
}

#[tokio::test]
async fn test_filter_constructor_bounds_nested_value_inspection() {
    let filter = Filter::new("text", "provider.nested", nested_list(100));
    assert_refused(filter, ErrorKind::InvalidValue, "depth of 8").await;
}

#[tokio::test]
async fn test_string_filter_operators_require_string_operands() {
    for operator in [
        Operator::StartsWith,
        Operator::EndsWith,
        Operator::ContainsText,
    ] {
        for value in [json!(1), json!(false), json!([])] {
            let filter = Filter::new("text", operator.clone(), value);
            assert_refused(filter, ErrorKind::InvalidType, "must be a string").await;
        }
    }
}
