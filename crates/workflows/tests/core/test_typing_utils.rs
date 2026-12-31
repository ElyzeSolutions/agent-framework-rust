use std::collections::{BTreeMap, BTreeSet};

use agent_framework_core::types::Message;
use agent_framework_workflows::{DataType, DataValue, WorkflowData};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

macro_rules! data {
    ($($name:ident as $kind:expr),+) => {
        $(impl WorkflowData for $name {
            fn data_type() -> DataType {
                $kind
            }
        })+
    };
}

data! {
    Point as DataType::named("point"),
    Path as DataType::named("path"),
    Decision as DataType::named("decision"),
    Never as DataType::named("never"),
    Choice as DataType::named("string"),
    Verdict as DataType::named("verdict"),
    Config as DataType::named("config"),
    TextOrInteger as DataType::OneOf(vec![String::data_type(), i64::data_type()])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Point {
    x: i64,
    y: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Path {
    points: Vec<Point>,
    label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum TextOrInteger {
    Text(String),
    Integer(i64),
}

/// Checks its values when it is read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Scores")]
struct Decision {
    scores: Vec<i64>,
}

#[derive(Deserialize)]
struct Scores {
    scores: Vec<i64>,
}

impl TryFrom<Scores> for Decision {
    type Error = String;

    fn try_from(Scores { scores }: Scores) -> Result<Self, String> {
        if scores.iter().any(|score| *score < 0) {
            return Err("scores must be non-negative".to_owned());
        }
        Ok(Self { scores })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Scores")]
struct Never;

impl TryFrom<Scores> for Never {
    type Error = std::io::Error;

    fn try_from(_: Scores) -> Result<Self, std::io::Error> {
        Err(std::io::Error::other("never valid"))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Choice {
    Approve,
    Revise,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Verdict {
    decision: Choice,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Config {
    weights: BTreeMap<String, f64>,
    tags: BTreeSet<String>,
    bounds: (i64, String),
}

/// Reads plain JSON as a type.
fn read<T: WorkflowData>(value: Value) -> Option<T> {
    DataValue::json(value).get()
}

fn is<T: WorkflowData>(value: impl WorkflowData) -> bool {
    value.into_value().is::<T>()
}

fn fits<S: WorkflowData, T: WorkflowData>() -> bool {
    S::data_type().fits(&T::data_type())
}

fn text() -> String {
    "text".to_owned()
}

fn one_of(types: &[DataType]) -> DataType {
    DataType::OneOf(types.to_vec())
}

#[test]
fn test_basic_types() {
    assert!(is::<i64>(5_i64) && is::<String>(text()));
    assert!(!is::<String>(5_i64) && !is::<i64>(text()));
}

#[test]
fn test_union_types() {
    assert!(is::<TextOrInteger>(5_i64) && is::<TextOrInteger>(text()));
    assert!(!is::<TextOrInteger>(5.5_f64));
}

#[test]
fn test_literal_types() {
    assert!(is::<Choice>("approve".to_owned()) && is::<String>(Choice::Revise));
    assert!(!is::<Choice>("invalid".to_owned()));
}

#[test]
fn test_list_types() {
    assert!(is::<Vec<i64>>(vec![1_i64, 2, 3]));
    assert!(!is::<Vec<String>>(vec![1_i64, 2, 3]));
    assert!(is::<Vec<TextOrInteger>>(vec![1_i64]));
    assert!(!is::<Vec<i64>>(5_i64));
}

#[test]
fn test_dict_types() {
    let map = || BTreeMap::from([(text(), 1_i64)]);
    assert!(is::<BTreeMap<String, i64>>(map()));
    assert!(!is::<BTreeMap<String, String>>(map()));
    assert!(is::<BTreeMap<String, TextOrInteger>>(map()));
}

#[test]
fn test_any_type() {
    assert!(is::<Value>(5_i64) && is::<Value>(text()) && is::<Value>(vec![1_i64]));
    assert!(is::<DataValue>(5_i64) && is::<DataValue>(Point { x: 1, y: 2 }));
}

#[test]
fn test_nested_types() {
    let nested = || vec![BTreeMap::from([(text(), vec![1_i64])])];
    assert!(is::<Vec<BTreeMap<String, Vec<i64>>>>(nested()));
    assert!(!is::<Vec<BTreeMap<String, Vec<String>>>>(nested()));
}

#[test]
fn test_custom_type() {
    assert!(is::<Point>(Point { x: 1, y: 2 }));
    assert!(!is::<Path>(Point { x: 1, y: 2 }));
}

#[test]
fn test_edge_cases() {
    assert!(is::<Vec<i64>>(Vec::<i64>::new()));
    assert!(is::<BTreeMap<String, i64>>(BTreeMap::<String, i64>::new()));
    assert!(is::<Option<i64>>(None::<i64>));
    assert!(!is::<Option<String>>(5_i64));
}

#[test]
fn test_serialize_type() {
    let json = |kind: DataType| serde_json::to_value(kind).unwrap();
    assert_eq!(json(i64::data_type()), json!("integer"));
    assert_eq!(json(String::data_type()), json!("string"));
    assert_eq!(json(f64::data_type()), json!("number"));
    assert_eq!(json(bool::data_type()), json!("boolean"));
    assert_eq!(json(Vec::<Value>::data_type()), json!({"list": "any"}));
    let map = BTreeMap::<String, i64>::data_type();
    assert_eq!(json(map), json!({"map": "integer"}));
    let option = Option::<Point>::data_type();
    assert_eq!(json(option), json!({"any_of": ["point", "null"]}));
}

#[test]
fn test_deserialize_type() {
    let read = |value: Value| serde_json::from_value::<DataType>(value).unwrap();
    assert_eq!(read(json!("integer")), i64::data_type());
    assert_eq!(read(json!("any")), DataType::Any);
    assert_eq!(read(json!({"list": "string"})), Vec::<String>::data_type());
    // A name that nobody knows is only a name. Nothing is looked up or loaded.
    assert_eq!(
        read(json!("other.module.Type")),
        DataType::named("other.module.Type")
    );
}

#[test]
fn test_serialize_deserialize_roundtrip() {
    for kind in [
        i64::data_type(),
        Value::data_type(),
        Point::data_type(),
        Vec::<Vec<String>>::data_type(),
        BTreeMap::<String, Vec<Point>>::data_type(),
        TextOrInteger::data_type(),
    ] {
        let text = serde_json::to_string(&kind).unwrap();
        assert_eq!(serde_json::from_str::<DataType>(&text).unwrap(), kind);
    }
}

#[test]
fn test_deserialize_type_error_handling() {
    for wrong in [json!(5), json!({"set": "integer"}), json!(null)] {
        assert!(serde_json::from_value::<DataType>(wrong).is_err());
    }
}

#[test]
fn test_type_compatibility_basic() {
    assert!(fits::<String, String>() && fits::<i64, i64>());
    assert!(fits::<String, Value>() && fits::<Vec<i64>, Value>());
    assert!(fits::<Value, String>() && fits::<Value, Vec<i64>>());
    assert!(fits::<Value, TextOrInteger>() && fits::<Vec<Value>, Vec<String>>());
    assert!(!fits::<Point, Path>() && !fits::<String, i64>());
}

#[test]
fn test_type_compatibility_bare_container() {
    assert!(fits::<Vec<String>, Vec<Value>>() && fits::<Vec<Value>, Vec<String>>());
    assert!(fits::<BTreeMap<String, i64>, BTreeMap<String, Value>>());
    assert!(!fits::<Vec<String>, BTreeMap<String, Value>>());
    assert!(!fits::<BTreeMap<String, Value>, Vec<String>>());
    assert!(!fits::<Vec<String>, String>());
}

#[test]
fn test_type_compatibility_unions() {
    let [text, integer, number] = [String::data_type(), i64::data_type(), f64::data_type()];
    let two = one_of(&[text.clone(), integer.clone()]);
    let three = one_of(&[text.clone(), integer.clone(), number.clone()]);
    assert!(text.fits(&two) && integer.fits(&two) && !number.fits(&two));
    assert!(two.fits(&three) && !three.fits(&two));
}

#[test]
fn test_type_compatibility_literals() {
    assert!(fits::<Choice, String>() && fits::<Choice, Option<String>>());
    assert!(fits::<Vec<Choice>, Vec<String>>() && !fits::<Choice, i64>());
}

#[test]
fn test_type_compatibility_collections() {
    let either = one_of(&[String::data_type(), Point::data_type()]);
    let list = Vec::<Point>::data_type();
    assert!(list.fits(&DataType::list(either.clone())));
    assert!(Vec::<String>::data_type().fits(&DataType::list(either.clone())));
    assert!(!DataType::list(either).fits(&list));
    let (map, wide) = (
        BTreeMap::<String, i64>::data_type(),
        BTreeMap::<String, TextOrInteger>::data_type(),
    );
    assert!(map.fits(&wide) && !wide.fits(&map));
}

#[test]
fn test_type_compatibility_complex() {
    assert!(fits::<
        Vec<BTreeMap<String, String>>,
        Vec<BTreeMap<String, TextOrInteger>>,
    >());
    assert!(!fits::<
        Vec<BTreeMap<String, Point>>,
        Vec<BTreeMap<String, i64>>,
    >());
}

#[test]
fn test_coerce_already_correct_type() {
    assert_eq!(read::<i64>(json!(42)), Some(42));
    assert_eq!(read::<String>(json!("hello")), Some("hello".to_owned()));
    assert_eq!(read::<bool>(json!(true)), Some(true));
}

#[test]
fn test_coerce_int_to_float() {
    assert_eq!(read::<f64>(json!(1)), Some(1.0));
}

#[test]
fn test_coerce_dict_to_dataclass() {
    assert_eq!(read(json!({"x": 1, "y": 2})), Some(Point { x: 1, y: 2 }));
}

#[test]
fn test_coerce_dict_to_dataclass_bad_keys_returns_original() {
    let value = DataValue::json(json!({"a": 1, "b": 2}));
    assert_eq!(value.get::<Point>(), None);
    // The value itself stays as it is.
    assert_eq!(value.to_json().unwrap(), json!({"a": 1, "b": 2}));
}

#[test]
fn test_coerce_non_concrete_target_returns_original() {
    let integer = TextOrInteger::Integer(42);
    assert_eq!(read::<TextOrInteger>(json!(42)), Some(integer));
    assert_eq!(read::<TextOrInteger>(json!({"x": 1})), None);
}

#[test]
fn test_coerce_unrelated_types_returns_original() {
    assert_eq!(read::<i64>(json!("hello")), None);
    assert_eq!(read::<String>(json!(2.5)), None);
    assert_eq!(read::<BTreeMap<String, i64>>(json!([1, 2])), None);
}

#[test]
fn test_coerce_dict_to_dataclass_coerces_nested_fields() {
    let path = read(json!({"points": [{"x": 1, "y": 2}], "label": null}));
    let expected = Path {
        points: vec![Point { x: 1, y: 2 }],
        label: None,
    };
    assert_eq!(path, Some(expected));
}

#[test]
fn test_coerce_dict_to_dataclass_rejects_bad_field_values() {
    assert_eq!(read::<Point>(json!({"x": 1, "y": "two"})), None);
    assert_eq!(read::<Point>(json!({"x": null, "y": 2})), None);
}

#[test]
fn test_coerce_dict_to_dataclass_respects_post_init_validation() {
    let scores = vec![1, 2];
    assert_eq!(read(json!({"scores": [1, 2]})), Some(Decision { scores }));
    assert_eq!(read::<Decision>(json!({"scores": [-1]})), None);
    assert_eq!(read::<Decision>(json!({"scores": ["high"]})), None);
}

#[test]
fn test_coerce_dict_to_dataclass_survives_arbitrary_constructor_errors() {
    assert_eq!(read::<Never>(json!({"scores": [1]})), None);
}

#[test]
fn test_coerce_container_targets_return_input_on_item_mismatch() {
    assert_eq!(read::<Vec<i64>>(json!([1, "x"])), None);
    assert_eq!(read::<BTreeMap<String, i64>>(json!({"a": "x"})), None);
}

#[test]
fn test_coerce_dict_to_dataclass_checks_literal_fields() {
    let decision = Choice::Approve;
    assert_eq!(
        read(json!({"decision": "approve"})),
        Some(Verdict { decision })
    );
    assert_eq!(
        read::<Verdict>(json!({"decision": "delete-everything"})),
        None
    );
}

#[test]
fn test_coerce_dict_to_dataclass_coerces_container_fields() {
    let config = json!({"weights": {"x": 1}, "tags": ["a"], "bounds": [1, "high"]});
    let expected = Config {
        weights: [("x".to_owned(), 1.0)].into(),
        tags: ["a".to_owned()].into(),
        bounds: (1, "high".to_owned()),
    };
    assert_eq!(read(config), Some(expected));
}

#[test]
fn test_coerce_bool_is_not_treated_as_float() {
    assert_eq!(read::<f64>(json!(true)), None);
}

#[test]
fn test_coerce_dict_to_serialization_mixin_type() {
    let message = json!({"role": "user", "contents": [{"type": "text", "text": "hi"}]});
    assert_eq!(read::<Message>(message).unwrap().text(), "hi");
    assert!(read::<Message>(json!({"contents": 5})).is_none());
}

#[test]
fn test_coerce_union_target_picks_matching_member() {
    let point = Some(Point { x: 1, y: 2 });
    assert_eq!(read::<Option<Point>>(json!({"x": 1, "y": 2})), Some(point));
}

#[test]
fn test_coerce_list_target_coerces_items() {
    assert_eq!(
        read(json!([{"x": 1, "y": 2}])),
        Some(vec![Point { x: 1, y: 2 }])
    );
}

#[test]
fn test_coerce_any_returns_original() {
    assert_eq!(read::<Value>(json!(42)), Some(json!(42)));
}
