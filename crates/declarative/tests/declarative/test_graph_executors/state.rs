mod test_declarative_workflow_state {
    use agent_framework_declarative::{Record, WorkflowState};
    use serde_json::json;

    use crate::support::{gives, state};

    fn with_inputs(inputs: serde_json::Value) -> WorkflowState {
        WorkflowState::new(Record::from(inputs.as_object().unwrap())).unwrap()
    }

    #[test]
    fn test_initialize_state() {
        let state = with_inputs(json!({"query": "test"}));
        assert_eq!(state.inputs().to_json()["query"], "test");
        assert!(state.outputs().is_empty());
        assert!(state.local().is_empty());
    }

    #[test]
    fn test_get_and_set_values() {
        let state = state(json!({"Local.counter": 5}));
        assert_eq!(state.get("Local.counter").unwrap().to_json(), 5);
    }

    #[test]
    fn test_get_inputs() {
        let inputs = json!({"name": "Alice", "age": 30});
        let state = with_inputs(inputs.clone());
        assert_eq!(
            state.get("Workflow.Inputs.name").unwrap().to_json(),
            "Alice"
        );
        assert_eq!(state.get("Workflow.Inputs").unwrap().to_json(), inputs);
    }

    #[test]
    fn test_append_value() {
        let mut state = state(json!({}));
        state.append("Local.items", "first").unwrap();
        assert_eq!(
            state.get("Local.items").unwrap().to_json(),
            json!(["first"])
        );
        state.append("Local.items", "second").unwrap();
        assert_eq!(
            state.get("Local.items").unwrap().to_json(),
            json!(["first", "second"])
        );
    }

    #[test]
    fn test_eval_expression() {
        let state = state(json!({}));
        gives(&state, "plain text", "plain text");
        gives(&state, "=true", true);
        gives(&state, "=false", false);
        gives(&state, "=\"hello\"", "hello");
        gives(&state, "=42", 42);
    }
}

mod test_power_fx_conditional_import {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_concatenation_literals_without_engine() {
        let cases = [
            ("\"hello\", \" world\"", "hello world"),
            ("\"\", \"\"", ""),
            ("\"a\"\"b\", \"c\"", "a\"bc"),
            ("\"a,b(c)\", \"d\"", "a,b(c)d"),
            ("'legacy', ' strings'", "legacy strings"),
        ];
        let state = state(json!({}));
        for function in ["Concat", "Concatenate"] {
            for (arguments, expected) in cases {
                gives(&state, &format!("={function}({arguments})"), expected);
            }
        }
    }

    #[test]
    fn test_eval_passes_through_plain_strings_without_engine() {
        let state = state(json!({}));
        gives(&state, "hello world", "hello world");
        gives(&state, "", "");
    }
}
