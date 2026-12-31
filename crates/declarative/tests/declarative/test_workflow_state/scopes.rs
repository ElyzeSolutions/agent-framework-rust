mod test_workflow_state_initialization {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_empty_initialization() {
        let state = state(json!({}));
        for scope in [
            state.inputs(),
            state.outputs(),
            state.local(),
            state.agent(),
        ] {
            assert!(scope.is_empty());
        }
    }

    #[test]
    fn test_initialization_with_inputs() {
        let inputs = Record::new().with("query", "Hello").with("count", 5);
        let state = WorkflowState::new(inputs.clone()).unwrap();
        assert_eq!(state.inputs(), &inputs);
        assert!(state.outputs().is_empty());
    }

    #[test]
    fn test_inputs_are_immutable() {
        let mut state = WorkflowState::new(Record::new().with("query", "Hello")).unwrap();
        let error = state.set("Workflow.Inputs.query", "Modified").unwrap_err();
        assert!(error.to_string().contains("Cannot modify Workflow.Inputs"));
        assert_eq!(state.get("Workflow.Inputs.query"), Some(&"Hello".into()));
    }
}

mod test_workflow_state_get_set {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_set_and_get_turn_variable() {
        let state = state(json!({"Local.counter": 10}));
        assert_eq!(state.get("Local.counter"), Some(&10.into()));
    }

    #[test]
    fn test_set_and_get_nested_turn_variable() {
        let state = state(json!({"Local.data.nested.value": "test"}));
        assert_eq!(state.get("Local.data.nested.value"), Some(&"test".into()));
    }

    #[test]
    fn test_set_and_get_workflow_output() {
        let state = state(json!({"Workflow.Outputs.result": "success"}));
        assert_eq!(
            state.get("Workflow.Outputs.result"),
            Some(&"success".into())
        );
        assert_eq!(state.outputs().get("result"), Some(&"success".into()));
    }

    #[test]
    fn test_get_with_default() {
        let state = state(json!({}));
        assert_eq!(state.get("Local.nonexistent"), None);
    }

    #[test]
    fn test_get_workflow_inputs() {
        let state = WorkflowState::new(Record::new().with("query", "test")).unwrap();
        assert_eq!(state.get("Workflow.Inputs.query"), Some(&"test".into()));
    }

    #[test]
    fn test_set_custom_namespace() {
        let state = state(json!({"custom.myvar": "value"}));
        assert_eq!(state.get("custom.myvar"), Some(&"value".into()));
    }
}

mod test_workflow_state_append {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_append_to_nonexistent_list() {
        let mut state = state(json!({}));
        state.append("Local.results", "item1").unwrap();
        assert_eq!(state.get("Local.results"), Some(&vec!["item1"].into()));
    }

    #[test]
    fn test_append_to_existing_list() {
        let mut state = state(json!({"Local.results": ["item1"]}));
        state.append("Local.results", "item2").unwrap();
        let expected = vec!["item1", "item2"].into();
        assert_eq!(state.get("Local.results"), Some(&expected));
    }

    #[test]
    fn test_append_to_non_list_raises() {
        let mut state = state(json!({"Local.value": "not a list"}));
        let error = state.append("Local.value", "item").unwrap_err();
        assert!(error.to_string().contains("Cannot append to non-list"));
        assert_eq!(state.get("Local.value"), Some(&"not a list".into()));
    }
}

mod test_workflow_state_agent_result {
    use agent_framework_declarative::{Record, Value, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    fn with_result(result: serde_json::Value) -> WorkflowState {
        let mut state = state(json!({}));
        let Value::Record(result) = Value::from(result) else {
            panic!("no record")
        };
        state.set_agent(result).unwrap();
        state
    }

    #[test]
    fn test_set_agent_result() {
        let state = with_result(json!({
            "text": "Agent response",
            "messages": [{"role": "assistant", "content": "Hello"}],
            "toolCalls": [{"name": "tool1"}],
        }));
        assert_eq!(state.agent().get("text"), Some(&"Agent response".into()));
        for name in ["messages", "toolCalls"] {
            let rows = state.agent().get(name).and_then(Value::as_table).unwrap();
            assert_eq!(rows.len(), 1);
        }
    }

    #[test]
    fn test_get_agent_result_via_path() {
        let state = with_result(json!({"text": "Response"}));
        assert_eq!(state.get("Agent.text"), Some(&"Response".into()));
    }

    #[test]
    fn test_reset_agent() {
        let mut state = with_result(json!({"text": "Response"}));
        state.set_agent(Record::new()).unwrap();
        assert!(state.agent().is_empty());
    }
}

mod test_workflow_state_conversation {
    use agent_framework_declarative::Value;
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_add_conversation_message() {
        let mut state = state(json!({}));
        let message = Value::from(json!({"role": "user", "content": "Hello"}));
        state.add_message(message.clone()).unwrap();
        let messages = state.conversation().get("messages");
        assert_eq!(messages, Some(&Value::Table(vec![message])));
    }

    #[test]
    fn test_get_conversation_history() {
        let mut state = state(json!({}));
        for text in ["Hi", "Hello"] {
            state.add_message(json!({"content": text})).unwrap();
        }
        let history = state.get("Conversation.history").unwrap();
        assert_eq!(history.as_table().unwrap().len(), 2);
    }
}

mod test_workflow_state_clone {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_clone_creates_copy() {
        let mut state = WorkflowState::new(Record::new().with("query", "test")).unwrap();
        state.set("Local.counter", 5).unwrap();
        let cloned = state.clone();
        assert_eq!(cloned.get("Workflow.Inputs.query"), Some(&"test".into()));
        assert_eq!(cloned.get("Local.counter"), Some(&5.into()));
    }

    #[test]
    fn test_clone_is_independent() {
        let state = state(json!({"Local.value": "original"}));
        let mut cloned = state.clone();
        cloned.set("Local.value", "modified").unwrap();
        assert_eq!(state.get("Local.value"), Some(&"original".into()));
        assert_eq!(cloned.get("Local.value"), Some(&"modified".into()));
    }
}

mod test_workflow_state_reset_turn {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_reset_local_clears_turn_variables() {
        let mut state = state(json!({"Local.var1": "value1", "Local.var2": "value2"}));
        state.clear_local().unwrap();
        assert_eq!(state.get("Local.var1"), None);
        assert_eq!(state.get("Local.var2"), None);
        assert!(state.local().is_empty());
    }

    #[test]
    fn test_reset_local_preserves_other_state() {
        let mut state = WorkflowState::new(Record::new().with("query", "test")).unwrap();
        state.set("Workflow.Outputs.result", "done").unwrap();
        state.set("Local.temp", "will be cleared").unwrap();
        state.clear_local().unwrap();
        assert_eq!(state.get("Workflow.Inputs.query"), Some(&"test".into()));
        assert_eq!(state.get("Workflow.Outputs.result"), Some(&"done".into()));
    }
}

mod test_workflow_state_set_errors {
    use serde_json::json;

    use crate::support::state;

    #[track_caller]
    fn is_refused(path: &str, reason: &str) {
        let error = state(json!({})).set(path, "value").unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }

    #[test]
    fn test_set_workflow_directly_raises() {
        is_refused("Workflow", "Cannot set 'Workflow' directly");
    }

    #[test]
    fn test_set_unknown_workflow_namespace_raises() {
        is_refused("Workflow.Unknown.path", "Unknown Workflow namespace");
    }

    #[test]
    fn test_set_namespace_root_raises() {
        is_refused("Local", "Cannot replace entire namespace");
    }
}

mod test_workflow_state_get_edge_cases {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_get_empty_path() {
        assert_eq!(state(json!({})).get(""), None);
    }

    #[test]
    fn test_get_unknown_namespace() {
        assert_eq!(state(json!({})).get("Unknown.path"), None);
    }

    #[test]
    fn test_get_with_object_attribute() {
        let state = state(json!({"Local.obj": {"attr": "attribute_value"}}));
        assert_eq!(state.get("Local.obj.attr"), Some(&"attribute_value".into()));
    }

    #[test]
    fn test_get_unknown_workflow_subspace() {
        assert_eq!(state(json!({})).get("Workflow.Unknown.path"), None);
    }
}

mod test_workflow_state_conversation_id_init {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_conversation_id_is_not_default() {
        let state = state(json!({}));
        let id = state.conversation_id().unwrap();
        let sizes: Vec<_> = id.split('-').map(str::len).collect();
        assert_eq!(sizes, [8, 4, 4, 4, 12]);
        assert!(
            id.replace('-', "")
                .chars()
                .all(|sign| sign.is_ascii_hexdigit())
        );
    }

    #[test]
    fn test_conversations_dict_initialized() {
        let state = state(json!({}));
        let id = state.conversation_id().unwrap();
        let conversation = state.get(&format!("System.conversations.{id}")).unwrap();
        assert_eq!(conversation.to_json(), json!({"id": id, "messages": []}));
    }

    #[test]
    fn test_each_instance_generates_unique_id() {
        let (first, second) = (state(json!({})), state(json!({})));
        assert_ne!(first.conversation_id(), second.conversation_id());
    }
}
