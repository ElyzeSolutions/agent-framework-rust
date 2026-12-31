use agent_framework_workflows::State;
use serde_json::{Value, json};

fn state(values: &[(&str, Value)]) -> State {
    let state = State::new();
    for (key, value) in values {
        state.set(*key, value).unwrap();
    }
    state
}

fn committed(values: &[(&str, Value)]) -> State {
    let state = state(values);
    state.commit();
    state
}

mod test_state_basic_operations {
    use super::{State, committed, json, state};

    #[test]
    fn test_set_and_get() {
        let state = state(&[("key", json!("value"))]);
        assert_eq!(state.get::<String>("key").unwrap().unwrap(), "value");
    }

    #[test]
    fn test_set_does_not_alias_caller_value() {
        let state = State::new();
        let mut value = vec!["step-1"];
        state.set("key", &value).unwrap();
        value.push("step-2");
        assert_eq!(state.json("key"), Some(json!(["step-1"])));
    }

    #[test]
    fn test_get_does_not_expose_pending_value() {
        let state = state(&[("key", json!(["step-1"]))]);
        let mut value: Vec<String> = state.get("key").unwrap().unwrap();
        value.push("step-2".to_owned());
        assert_eq!(state.json("key"), Some(json!(["step-1"])));
    }

    #[test]
    fn test_get_does_not_expose_committed_value() {
        let state = committed(&[("key", json!(["step-1"]))]);
        let mut value: Vec<String> = state.get("key").unwrap().unwrap();
        value.push("step-2".to_owned());
        assert_eq!(state.json("key"), Some(json!(["step-1"])));
    }

    #[test]
    fn test_get_mutate_set_updates_state() {
        let state = committed(&[("key", json!(["step-1"]))]);
        let mut value: Vec<String> = state.get("key").unwrap().unwrap();
        value.push("step-2".to_owned());
        state.set("key", value).unwrap();
        assert_eq!(state.json("key"), Some(json!(["step-1", "step-2"])));
    }

    #[test]
    fn test_get_with_default() {
        let state = State::new();
        assert_eq!(state.get::<String>("missing").unwrap(), None);
        let value = state.get("missing").unwrap();
        assert_eq!(value.unwrap_or("default".to_owned()), "default");
    }

    /// Reading as a type is the check of a value.
    #[test]
    fn test_validation_uses_pending_then_committed_values() {
        let state = committed(&[("key", json!("committed"))]);
        assert_eq!(state.get::<String>("key").unwrap().unwrap(), "committed");
        state.set("key", 5).unwrap();
        assert!(state.get::<String>("key").is_err());
        assert_eq!(state.get::<i64>("key").unwrap(), Some(5));
    }

    #[test]
    fn test_validation_skips_missing_and_pending_deleted_values() {
        let state = committed(&[("key", json!("value"))]);
        state.delete("key").unwrap();
        assert_eq!(state.get::<i64>("missing").unwrap(), None);
        assert_eq!(state.get::<i64>("key").unwrap(), None);
    }

    #[test]
    fn test_validation_failure_leaves_state_unchanged() {
        let state = state(&[("key", json!({"value": "original"}))]);
        assert!(state.get::<i64>("key").is_err());
        assert_eq!(state.json("key"), Some(json!({"value": "original"})));
    }

    #[test]
    fn test_has_returns_true_for_existing_key() {
        assert!(state(&[("key", json!("value"))]).has("key"));
    }

    #[test]
    fn test_has_returns_false_for_missing_key() {
        assert!(!State::new().has("missing"));
    }

    #[test]
    fn test_delete_existing_key() {
        let state = committed(&[("key", json!("value"))]);
        state.delete("key").unwrap();
        state.commit();
        assert!(!state.has("key"));
        assert_eq!(state.json("key"), None);
    }

    #[test]
    fn test_delete_missing_key_raises() {
        let error = State::new().delete("missing").unwrap_err();
        assert!(error.message().contains("Key 'missing' not found"));
    }

    #[test]
    fn test_clear() {
        let state = committed(&[("key1", json!("value1"))]);
        state.set("key2", "value2").unwrap();
        state.clear();
        assert!(!state.has("key1") && !state.has("key2"));
    }
}

mod test_superstep_caching {
    use super::{State, committed, json, state};

    #[test]
    fn test_set_writes_to_pending_not_committed() {
        let state = state(&[("key", json!("value"))]);
        assert!(state.export().is_empty());
        assert_eq!(state.json("key"), Some(json!("value")));
    }

    #[test]
    fn test_commit_moves_pending_to_committed() {
        let state = committed(&[("key", json!("value"))]);
        // Nothing waits any more, so a discard changes nothing.
        state.discard();
        assert_eq!(state.export().get("key"), Some(&json!("value")));
        assert_eq!(state.json("key"), Some(json!("value")));
    }

    #[test]
    fn test_discard_clears_pending_without_committing() {
        let state = committed(&[("existing", json!("original"))]);
        state.set("existing", "modified").unwrap();
        state.set("new_key", "new_value").unwrap();
        state.discard();
        assert_eq!(state.json("existing"), Some(json!("original")));
        assert_eq!(state.json("new_key"), None);
    }

    #[test]
    fn test_pending_overrides_committed_on_get() {
        let state = committed(&[("key", json!("committed"))]);
        state.set("key", "pending").unwrap();
        assert_eq!(state.json("key"), Some(json!("pending")));
        assert_eq!(state.export().get("key"), Some(&json!("committed")));
    }

    #[test]
    fn test_multiple_sets_before_commit() {
        let state = State::new();
        for value in ["first", "second", "third"] {
            state.set("key", value).unwrap();
        }
        assert_eq!(state.json("key"), Some(json!("third")));
        state.commit();
        assert_eq!(state.export().get("key"), Some(&json!("third")));
    }
}

mod test_delete_with_superstep_caching {
    use super::{committed, json, state};

    #[test]
    fn test_delete_pending_only_key() {
        let state = state(&[("key", json!("value"))]);
        state.delete("key").unwrap();
        assert!(!state.has("key"));
        state.commit();
        assert!(state.export().is_empty());
    }

    #[test]
    fn test_delete_committed_key_marks_for_deletion() {
        let state = committed(&[("key", json!("value"))]);
        state.delete("key").unwrap();
        assert!(!state.has("key"));
        assert_eq!(state.json("key"), None);
        assert!(state.export().contains_key("key"));
    }

    #[test]
    fn test_delete_committed_key_removed_on_commit() {
        let state = committed(&[("key", json!("value"))]);
        state.delete("key").unwrap();
        state.commit();
        assert!(!state.export().contains_key("key"));
    }

    #[test]
    fn test_delete_key_in_both_pending_and_committed() {
        let state = committed(&[("key", json!("committed"))]);
        state.set("key", "pending").unwrap();
        state.delete("key").unwrap();
        assert!(!state.has("key"));
        state.commit();
        assert!(state.export().is_empty());
    }

    #[test]
    fn test_discard_after_delete_restores_committed_value() {
        let state = committed(&[("key", json!("value"))]);
        state.delete("key").unwrap();
        state.discard();
        assert_eq!(state.json("key"), Some(json!("value")));
    }
}

mod test_failure_scenarios {
    use super::{Value, committed, json};

    #[test]
    fn test_failure_before_commit_preserves_committed_state() {
        let state = committed(&[("key1", json!("original1")), ("key2", json!("original2"))]);
        state.set("key1", "modified").unwrap();
        state.set("key3", "new").unwrap();
        state.discard();
        assert_eq!(state.json("key1"), Some(json!("original1")));
        assert_eq!(state.json("key2"), Some(json!("original2")));
        assert_eq!(state.json("key3"), None);
    }

    #[test]
    fn test_no_partial_commits() {
        let state = committed(&[]);
        for key in ["a", "b", "c"] {
            state.set(key, 1).unwrap();
            assert!(state.export().is_empty());
        }
        state.commit();
        assert_eq!(
            Value::Object(state.export()),
            json!({"a": 1, "b": 1, "c": 1})
        );
    }

    #[test]
    fn test_repeated_supersteps_are_isolated() {
        let state = committed(&[("counter", json!(1))]);
        state.set("counter", 2).unwrap();
        state.discard();
        assert_eq!(state.json("counter"), Some(json!(1)));
        state.set("counter", 3).unwrap();
        state.commit();
        assert_eq!(state.json("counter"), Some(json!(3)));
    }
}

mod test_export_import {
    use super::{State, Value, committed, json, state};
    use agent_framework_core::types::JsonMap;

    fn map(value: Value) -> JsonMap {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn test_export_returns_committed_only() {
        let state = committed(&[("committed", json!("value"))]);
        state.set("pending", "value").unwrap();
        assert_eq!(state.export(), map(json!({"committed": "value"})));
    }

    #[test]
    fn test_import_merges_into_committed() {
        let state = committed(&[("existing", json!("value"))]);
        state.import(map(json!({"imported": "new"})));
        let expected = map(json!({"existing": "value", "imported": "new"}));
        assert_eq!(state.export(), expected);
    }

    #[test]
    fn test_import_does_not_affect_pending() {
        let state = state(&[("pending_key", json!("pending_value"))]);
        state.import(map(json!({"imported": "value"})));
        assert_eq!(state.json("pending_key"), Some(json!("pending_value")));
        assert!(!state.export().contains_key("pending_key"));
    }

    #[test]
    fn test_export_isolates_nested_mutable_values() {
        let state = committed(&[
            ("history", json!(["step-1"])),
            ("settings", json!({"enabled": true})),
        ]);
        let exported = state.export();
        state.set("history", json!(["step-1", "step-2"])).unwrap();
        state.set("settings", json!({"enabled": false})).unwrap();
        state.commit();
        let before = json!({"history": ["step-1"], "settings": {"enabled": true}});
        assert_eq!(exported, map(before));
    }

    #[test]
    fn test_exported_dict_does_not_mutate_state() {
        let state = committed(&[("key", json!("value"))]);
        let mut exported = state.export();
        exported.insert("added".to_owned(), json!(true));
        exported.remove("key");
        assert_eq!(state.json("key"), Some(json!("value")));
        assert!(!state.has("added"));
    }

    #[test]
    fn test_import_does_not_alias_caller_state() {
        let state = State::new();
        let mut incoming = map(json!({"history": ["step-1"]}));
        state.import(incoming.clone());
        incoming.insert("history".to_owned(), json!(["step-1", "step-2"]));
        assert_eq!(state.json("history"), Some(json!(["step-1"])));
    }

    #[test]
    fn test_export_import_roundtrip_isolates_snapshot() {
        let snapshot = committed(&[("history", json!(["step-1"]))]).export();
        let restored = State::new();
        restored.import(snapshot.clone());
        restored
            .set("history", json!(["step-1", "step-2"]))
            .unwrap();
        restored.commit();
        assert_eq!(snapshot, map(json!({"history": ["step-1"]})));
    }
}
