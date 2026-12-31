//! Python: `core/tests/workflow/test_checkpoint_decode.py`. The value goes through the text of a checkpoint and back to its type.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Debug;

use agent_framework_workflows::{DataType, DataValue, State, WorkflowData};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::test_checkpoint::values::time;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Request {
    request_id: String,
    prompt: String,
}

impl WorkflowData for Request {
    fn data_type() -> DataType {
        DataType::named("sample_request")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Response {
    data: String,
    original_request: Request,
}

fn request(id: &str) -> Request {
    let prompt = format!("prompt of {id}");
    Request {
        request_id: id.into(),
        prompt,
    }
}

fn response(id: &str) -> Response {
    Response {
        data: "approve".into(),
        original_request: request(id),
    }
}

/// Keeps a value in the state, writes the state as text, and reads it in a new state.
fn comes_back<T: Debug + PartialEq + Serialize + DeserializeOwned>(value: &T) {
    let state = State::new();
    state.set("value", value).unwrap();
    state.commit();
    let text = serde_json::to_string(&state.export()).unwrap();
    let state = State::new();
    state.import(serde_json::from_str(&text).unwrap());
    // `null` is a value, so the key is there also when `get` gives nothing.
    assert!(state.has("value"));
    let json = state.json("value").unwrap();
    assert_eq!(serde_json::from_value::<T>(json).unwrap(), *value);
}

#[test]
fn test_roundtrip_simple_dataclass() {
    comes_back(&request("test-123"));
}

#[test]
fn test_roundtrip_dataclass_with_nested_request() {
    comes_back(&response("abc"));
}

#[test]
fn test_roundtrip_nested_structures() {
    let requests = vec![request("req-1"), request("req-2")];
    let responses = BTreeMap::from([("req-1".to_owned(), response("req-1"))]);
    comes_back(&(requests, responses));
}

#[test]
fn test_roundtrip_datetime() {
    comes_back(&time());
}

#[test]
fn test_roundtrip_primitives() {
    for value in [
        json!("hello"),
        json!(42),
        json!(3.25),
        json!(true),
        json!(false),
        json!(null),
    ] {
        comes_back(&value);
    }
}

#[test]
fn test_roundtrip_dict_with_mixed_values() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Mixed {
        name: String,
        request: Request,
        count: usize,
    }
    comes_back(&Mixed {
        name: "test".into(),
        request: request("r1"),
        count: 5,
    });
}

#[test]
fn test_decode_string() {
    comes_back(&"hello".to_owned());
}

#[test]
fn test_decode_integer() {
    comes_back(&42);
}

#[test]
fn test_decode_none() {
    comes_back(&None::<String>);
}

#[test]
fn test_decode_plain_dict() {
    comes_back(&json!({ "a": 1, "b": "two" }));
}

#[test]
fn test_decode_plain_list() {
    comes_back(&json!([1, "two", 3.5]));
}

#[test]
fn test_decode_raises_on_type_mismatch() {
    let text = serde_json::to_string(&DataValue::new(request("r1"))).unwrap();
    let mut json: Value = serde_json::from_str(&text).unwrap();
    let same: DataValue = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(same.get::<Request>(), Some(request("r1")));
    // The JSON would fit, but the checkpoint says that it is another type.
    json["type"] = "another_type".into();
    let other: DataValue = serde_json::from_value(json).unwrap();
    assert_eq!(other.get::<Request>(), None);
}

#[test]
fn test_roundtrip_regular_class() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    #[serde(from = "String", into = "String")]
    struct Own(u8);
    impl From<String> for Own {
        fn from(text: String) -> Self {
            Self(text.parse().unwrap())
        }
    }
    impl From<Own> for String {
        fn from(own: Own) -> Self {
            own.0.to_string()
        }
    }
    impl Clone for Own {
        fn clone(&self) -> Self {
            Self(self.0)
        }
    }
    comes_back(&Own(7));
}

#[test]
fn test_roundtrip_tuple() {
    comes_back(&(1, "two".to_owned(), 3.5));
}

#[test]
fn test_roundtrip_set() {
    comes_back(&BTreeSet::from([1, 2, 3]));
}

#[test]
fn test_roundtrip_nested_tuple_in_dict() {
    comes_back(&BTreeMap::from([("items".to_owned(), (1, 2, 3))]));
}

#[test]
fn test_roundtrip_set_in_list() {
    let tags = BTreeSet::from([1, 2, 3]);
    comes_back(&vec![BTreeMap::from([("tags".to_owned(), tags)])]);
}
