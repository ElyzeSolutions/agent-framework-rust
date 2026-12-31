//! Paths of a definition reach values of the state, and nothing else. A value is data, so it has no members beside its fields.

mod test_state_member_access {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_member_rule_applies_across_namespaces() {
        let record = json!({"text": "hi"});
        for scope in [
            "Workflow.Outputs",
            "Local",
            "System",
            "Agent",
            "Conversation",
            "Custom",
        ] {
            let mut state = state(json!({}));
            state.set(&format!("{scope}.record"), &record).unwrap();
            assert_eq!(state.get(&format!("{scope}.record._private")), None);
            assert_eq!(
                state.get(&format!("{scope}.record.text")),
                Some(&"hi".into())
            );
        }
        let state = WorkflowState::new(Record::new().with("record", record)).unwrap();
        assert_eq!(state.get("Workflow.Inputs.record._private"), None);
        assert_eq!(state.get("Workflow.Inputs.record.text"), Some(&"hi".into()));
    }

    #[test]
    fn test_dictionary_keys_are_not_member_identifiers() {
        for key in [
            "_private",
            "__marker__",
            "text-other",
            "123",
            "text other",
            "text\n",
        ] {
            let state = state(json!({"Local.bag": {key: "dictionary-marker"}}));
            let value = state.get(&format!("Local.bag.{key}"));
            assert_eq!(value, Some(&"dictionary-marker".into()), "{key}");
        }
    }
}

mod test_get_rejects_invalid_paths {
    use serde_json::json;

    use crate::support::state;

    #[track_caller]
    fn is_nothing(path: &str) {
        for value in [json!({"text": "hi"}), json!("hi"), json!(["hi"]), json!(7)] {
            let state = state(json!({"Local.obj": value}));
            assert_eq!(state.get(path), None, "{path} of {value}");
        }
    }

    #[test]
    fn test_rejects_dunder_segment_via_attribute_access() {
        is_nothing("Local.obj.__class__");
    }

    #[test]
    fn test_rejects_full_env_exfil_chain() {
        is_nothing("Local.obj.__class__.__init__.__globals__.os.environ");
    }

    #[test]
    fn test_rejects_leading_underscore_via_attribute_access() {
        is_nothing("Local.obj._private");
    }

    #[test]
    fn test_rejects_invalid_chars_via_attribute_access() {
        is_nothing("Local.obj.text bar");
        is_nothing("Local.obj.text-bar");
    }

    #[test]
    fn test_rejects_empty_path_and_empty_segments() {
        for path in ["", ".", "Local.", ".Local"] {
            is_nothing(path);
        }
    }

    #[test]
    fn test_dict_keyed_dunder_is_not_attribute_access() {
        let state = state(json!({"Local.bag": {"__class__": "harmless-string"}}));
        assert_eq!(
            state.get("Local.bag.__class__"),
            Some(&"harmless-string".into())
        );
    }
}

mod test_get_allows_valid_paths {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_underscore_inside_identifier() {
        let state = state(json!({"Local.user_input": "ok"}));
        assert_eq!(state.get("Local.user_input"), Some(&"ok".into()));
    }

    #[test]
    fn test_mixed_case_identifiers() {
        let state = state(json!({"Local.UserInput": "u1", "Local.userInput": "u2"}));
        assert_eq!(state.get("Local.UserInput"), Some(&"u1".into()));
        assert_eq!(state.get("Local.userInput"), Some(&"u2".into()));
    }

    #[test]
    fn test_object_attribute_traversal_still_works() {
        let state = state(json!({"Local.msg": {"text": "hello"}}));
        assert_eq!(state.get("Local.msg.text"), Some(&"hello".into()));
    }

    #[test]
    fn test_nested_dict_traversal_still_works() {
        let state = state(json!({"Local.params": {"team": {"name": "alpha"}}}));
        assert_eq!(state.get("Local.params.team.name"), Some(&"alpha".into()));
    }

    #[test]
    fn test_uuid_and_hyphenated_dict_keys_are_allowed() {
        let path = "System.conversations.eb815014-06f1-4db6-b7c1-304ea135424f.messages";
        let state = state(json!({path: ["m1", "m2"]}));
        assert_eq!(state.get(path), Some(&vec!["m1", "m2"].into()));
    }
}

mod test_set_and_append {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_set_allows_underscore_inside_identifier() {
        let state = state(json!({"Local.user_input": "ok"}));
        assert_eq!(state.get("Local.user_input"), Some(&"ok".into()));
    }

    #[test]
    fn test_set_allows_uuid_and_hyphenated_dict_keys() {
        let path = "System.conversations.conv-test-1.messages";
        let state = state(json!({path: []}));
        assert_eq!(state.get(path).unwrap().to_json(), json!([]));
    }

    #[test]
    fn test_append_allows_uuid_and_hyphenated_dict_keys() {
        let path = "System.conversations.conv-42.messages";
        let message = json!({"role": "user", "text": "hi"});
        let mut state = state(json!({}));
        state.append(path, &message).unwrap();
        assert_eq!(state.get(path).unwrap().to_json(), json!([message]));
    }

    #[test]
    fn test_workflow_inputs_still_read_only() {
        let error = state(json!({})).set("Workflow.Inputs.x", 1).unwrap_err();
        assert!(error.to_string().contains("read-only"));
    }
}

mod test_set_rejects_invalid_paths {
    use serde_json::json;

    use crate::support::state;

    const BAD_PATHS: [&str; 4] = ["", "Local.", "Local..foo", ".Local"];

    #[test]
    fn test_set_rejects_empty_segment() {
        for path in BAD_PATHS {
            let error = state(json!({})).set(path, "x").unwrap_err();
            assert!(error.to_string().contains("empty segments are not allowed"));
        }
    }

    #[test]
    fn test_append_rejects_empty_segment() {
        for path in BAD_PATHS {
            let error = state(json!({})).append(path, "x").unwrap_err();
            assert!(error.to_string().contains("empty segments are not allowed"));
        }
    }

    #[test]
    fn test_set_rejection_makes_no_partial_write() {
        let mut state = state(json!({"Local.user_input": "pre"}));
        state.set("Local.", "value").unwrap_err();
        assert_eq!(state.local().to_json().len(), 1);
        assert_eq!(state.get("Local."), None);
        assert_eq!(state.get("Local.user_input"), Some(&"pre".into()));
    }

    #[test]
    fn test_append_rejection_makes_no_partial_write() {
        let mut state = state(json!({"Local.items": ["a"]}));
        state.append("Local.", "value").unwrap_err();
        let local = serde_json::Value::Object(state.local().to_json());
        assert_eq!(local, json!({"items": ["a"]}));
    }
}
