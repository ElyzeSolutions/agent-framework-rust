//! Python: `core/tests/workflow/test_checkpoint_encode.py`. Every value is plain JSON with the name of its type beside it.

use std::collections::BTreeMap;

use agent_framework_workflows::{DataType, DataValue, State, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::test_checkpoint::values::time;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Simple {
    name: String,
    value: i64,
}

impl WorkflowData for Simple {
    fn data_type() -> DataType {
        DataType::named("simple")
    }
}

fn simple(name: &str, value: i64) -> Simple {
    let name = name.into();
    Simple { name, value }
}

/// The JSON of a value in the state.
fn encode(value: impl Serialize) -> Value {
    let state = State::new();
    state.set("value", value).unwrap();
    state.json("value").unwrap()
}

/// JSON stays as it is.
fn stays(value: &Value) {
    assert_eq!(encode(value), *value);
}

#[test]
fn test_encode_string() {
    assert_eq!(encode("hello"), "hello");
}

#[test]
fn test_encode_integer() {
    assert_eq!(encode(42), 42);
}

#[test]
fn test_encode_float() {
    assert_eq!(encode(3.25), 3.25);
}

#[test]
fn test_encode_boolean_true() {
    assert_eq!(encode(true), true);
}

#[test]
fn test_encode_boolean_false() {
    assert_eq!(encode(false), false);
}

#[test]
fn test_encode_none() {
    assert_eq!(encode(None::<String>), Value::Null);
}

#[test]
fn test_encode_empty_dict() {
    stays(&json!({}));
}

#[test]
fn test_encode_simple_dict() {
    stays(&json!({ "name": "test", "count": 5, "active": true }));
}

#[test]
fn test_encode_dict_with_non_string_keys() {
    let data = BTreeMap::from([(1, "one"), (2, "two")]);
    assert_eq!(encode(data), json!({ "1": "one", "2": "two" }));
}

#[test]
fn test_encode_empty_list() {
    stays(&json!([]));
}

#[test]
fn test_encode_simple_list() {
    stays(&json!([1, 2, 3, "four"]));
}

#[test]
fn test_encode_tuple() {
    assert_eq!(encode((1, 2, 3)), json!([1, 2, 3]));
}

#[test]
fn test_encode_set() {
    let set = std::collections::BTreeSet::from([3, 1, 2]);
    assert_eq!(encode(set), json!([1, 2, 3]));
}

#[test]
fn test_encode_nested_dict() {
    stays(&json!({ "outer": { "inner": { "value": 42 } } }));
}

#[test]
fn test_encode_list_of_dicts() {
    stays(&json!([{ "a": 1 }, { "b": 2 }]));
}

#[test]
fn test_encode_simple_dataclass() {
    let wanted = json!({ "name": "test", "value": 42 });
    assert_eq!(encode(simple("test", 42)), wanted);
}

#[test]
fn test_encode_nested_dataclass() {
    #[derive(Serialize)]
    struct Nested {
        outer_name: String,
        inner: Simple,
    }
    let nested = Nested {
        outer_name: "outer".into(),
        inner: simple("inner", 10),
    };
    let wanted = json!({ "outer_name": "outer", "inner": { "name": "inner", "value": 10 } });
    assert_eq!(encode(nested), wanted);
}

#[test]
fn test_encode_list_of_dataclasses() {
    let data = DataValue::new(vec![simple("first", 1), simple("second", 2)]);
    let wanted = json!({
        "type": { "list": "simple" },
        "value": [{ "name": "first", "value": 1 }, { "name": "second", "value": 2 }],
    });
    assert_eq!(serde_json::to_value(data).unwrap(), wanted);
}

#[test]
fn test_encode_dict_with_dataclass_values() {
    let data = BTreeMap::from([("item1".to_owned(), simple("first", 1))]);
    let wanted = json!({
        "type": { "map": "simple" },
        "value": { "item1": { "name": "first", "value": 1 } },
    });
    assert_eq!(serde_json::to_value(DataValue::new(data)).unwrap(), wanted);
}

#[test]
fn test_encode_datetime() {
    assert!(encode(time()).is_object());
}

#[test]
fn test_encode_type_marker_records_type_info() {
    let json = serde_json::to_value(DataValue::new(simple("test", 42))).unwrap();
    assert_eq!(json["type"], "simple");
}

#[test]
fn test_encode_result_is_json_serializable() {
    let data = json!({ "dc": encode(simple("test", 42)), "dt": encode(time()) });
    let text = serde_json::to_string(&encode(&data)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), data);
}

#[test]
fn test_encode_complex_mixed_structure() {
    stays(&json!({
        "string_value": "hello", "int_value": 42, "float_value": 3.25, "bool_value": true, "none_value": null,
        "list_value": [1, 2, 3], "nested_dict": { "a": 1, "b": 2 }, "dataclass_value": encode(simple("x", 1)),
    }));
}

/// The fields `type` and `value` of a checkpoint have no meaning inside of the data of a user.
fn is_only_data(data: &Value) {
    let text = serde_json::to_string(&DataValue::json(data.clone())).unwrap();
    let read: DataValue = serde_json::from_str(&text).unwrap();
    assert_eq!(read.get::<Value>().as_ref(), Some(data));
    stays(data);
}

#[test]
fn test_encode_round_trips_dict_with_pickle_marker_key() {
    is_only_data(&json!({ "type": "simple", "value": "some_value", "other_key": "test" }));
}

#[test]
fn test_encode_round_trips_nested_dict_with_pickle_marker_key() {
    is_only_data(&json!({ "items": [{ "type": "simple", "value": "some_value" }] }));
}

#[test]
fn test_decode_preserves_user_dict_matching_old_escape_shape() {
    is_only_data(
        &json!({ "__agent_framework_checkpoint_dict__": true, "value": { "safe": "data" } }),
    );
}
