//! .NET: `StateManagerTests.cs`.

use agent_framework_workflows::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    executor: String,
    key: String,
}

fn place() -> Place {
    Place {
        executor: "executor1".to_owned(),
        key: "key".to_owned(),
    }
}

fn filled() -> State {
    let state = State::new();
    state.set("text", "string").unwrap();
    state.set("number", 42).unwrap();
    state.set("place", place()).unwrap();
    state.set("json", json!("string")).unwrap();
    state
}

/// Each value is what it was, and it is no other type.
fn check(state: &State) {
    let json = |key: &str| state.get::<Value>(key).unwrap().unwrap();
    for key in ["text", "json"] {
        assert_eq!(json(key), json!("string"));
        assert_eq!(state.get::<String>(key).unwrap().unwrap(), "string");
        assert!(state.get::<i64>(key).is_err());
        assert!(state.get::<Place>(key).is_err());
    }
    assert_eq!(json("number"), json!(42));
    assert!(state.get::<String>("number").is_err());
    assert_eq!(state.get::<i64>("number").unwrap(), Some(42));
    assert!(state.get::<String>("place").is_err());
    assert_eq!(state.get::<Place>("place").unwrap(), Some(place()));
    assert_eq!(json("place")["executor"], "executor1");
}

#[test]
fn test_load_portable_value_state_async() {
    for commit in [true, false] {
        let state = filled();
        if commit {
            state.commit();
        }
        check(&state);
    }
}

#[test]
fn test_load_portable_value_state_after_serialization_async() {
    let state = filled();
    state.commit();
    let text = serde_json::to_string(&state.export()).unwrap();
    let restored = State::new();
    restored.import(serde_json::from_str(&text).unwrap());
    check(&restored);
}
