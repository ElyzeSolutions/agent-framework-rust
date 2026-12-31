use std::error::Error as _;

use agent_framework_core::Session;
use agent_framework_core::types::ErrorKind;
use agent_framework_testkit::reloaded;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Animal {
    id: i64,
    full_name: String,
}

fn animal() -> Animal {
    Animal {
        id: 1,
        full_name: "Tigger".to_owned(),
    }
}

#[test]
fn try_get_value_with_null_value_returns_true_and_null() {
    let session = Session::new();
    session.set("key", None::<String>);
    assert_eq!(session.get::<Option<String>>("key").unwrap(), Some(None));
    assert_eq!(session.get::<Option<String>>("other").unwrap(), None);
    assert!(session.contains("key") && !session.contains("other"));
}

#[test]
fn serialize_deserialize_with_null_value_roundtrips() {
    let session = Session::new();
    session.set("key", None::<String>);
    assert_eq!(json!(session)["state"], json!({"key": null}));
    let session = reloaded(&session);
    assert_eq!(json!(session)["state"], json!({"key": null}));
    assert_eq!(session.get::<Option<String>>("key").unwrap(), Some(None));
}

#[test]
fn json_serializer_serialize_empty_state_bag_returns_empty_object() {
    let json = json!(Session::new());
    assert_eq!(json.get("state"), Some(&json!({})));
}

#[test]
fn serialize_with_complex_object_returns_json_with_properties() {
    let session = Session::new();
    session.set("animal", animal());
    let state = json!(session)["state"].clone();
    assert_eq!(state["animal"], json!({"id": 1, "full_name": "Tigger"}));
}

#[test]
fn get_value_with_different_type_after_set_throws_invalid_operation_exception() {
    let session = Session::new();
    session.set("key", "text".to_owned());
    let error = session.get::<i64>("key").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
}

#[test]
fn get_value_with_different_type_after_deserialized_roundtrip_throws_invalid_operation_exception() {
    let session = Session::new();
    session.set("key", "text".to_owned());
    let error = reloaded(&session).get::<Animal>("key").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
}

#[test]
fn get_value_type_mismatch_exception_message_contains_both_type_names() {
    let session = Session::new();
    session.set("key", "text".to_owned());
    let error = session.get::<Animal>("key").unwrap_err();
    assert!(error.to_string().contains("'key'"), "{error}");
    let cause = error.source().unwrap().to_string();
    let has_both = cause.contains("string") && cause.contains("struct Animal");
    assert!(has_both, "{cause}");
}

#[test]
fn get_value_with_converter_returning_null_can_retry_with_different_options() {
    let session = Session::new();
    session.set("key", animal());
    for session in [&session, &reloaded(&session)] {
        session.get::<i64>("key").unwrap_err();
        session.update("key", |_: &mut Vec<String>| ()).unwrap_err();
        assert_eq!(session.get("key").unwrap(), Some(animal()));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn set_value_multiple_concurrent_writes_does_not_throw_async() {
    let session = Session::new();
    let mut writers = tokio::task::JoinSet::new();
    for number in 0..100 {
        let session = session.clone();
        writers.spawn(async move { session.set(&format!("key{number}"), number) });
    }
    writers.join_all().await;
    for number in 0..100 {
        assert_eq!(session.get(&format!("key{number}")).unwrap(), Some(number));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_writes_and_serialize_does_not_throw_async() {
    let session = Session::new();
    let mut work = tokio::task::JoinSet::new();
    for number in 0..50 {
        let writer = session.clone();
        work.spawn(async move { writer.set(&format!("key{number}"), animal()) });
        let reader = session.clone();
        work.spawn(async move {
            let text = serde_json::to_string(&reader).unwrap();
            let saved: Value = serde_json::from_str(&text).unwrap();
            for value in saved["state"].as_object().unwrap().values() {
                assert_eq!(*value, json!(animal()));
            }
        });
    }
    work.join_all().await;
    assert_eq!(session.state().unwrap().len(), 50);
}
