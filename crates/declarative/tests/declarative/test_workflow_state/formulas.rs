//! Formulas that read the variables.

mod test_workflow_state_power_fx {
    use agent_framework_declarative::{Record, Value, WorkflowState};
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_eval_non_expression() {
        let value = state(json!({})).eval("plain text").unwrap();
        assert_eq!(value, "plain text".into());
    }

    #[test]
    fn test_eval_if_expression_with_literal() {
        let state = state(json!({}));
        for literal in [json!(42), json!(["a", "b"])] {
            let value = Value::from(literal);
            assert_eq!(state.eval_all(&value).unwrap(), value);
        }
    }

    #[test]
    fn test_eval_if_expression_with_non_expression_string() {
        let value = state(json!({})).eval_all(&"plain text".into()).unwrap();
        assert_eq!(value, "plain text".into());
    }

    #[test]
    fn test_to_powerfx_symbols() {
        let mut state = WorkflowState::new(Record::new().with("query", "test")).unwrap();
        state.set("Local.counter", 5).unwrap();
        state.set("Workflow.Outputs.result", "done").unwrap();
        let names = state.names().to_json();
        assert_eq!(names["Workflow"]["Inputs"]["query"], "test");
        assert_eq!(names["Workflow"]["Outputs"]["result"], "done");
        assert_eq!(names["Local"]["counter"], 5);
    }
}

mod test_workflow_state_eval_simple {
    use agent_framework_declarative::{Number, Record, Value, WorkflowState};
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_negation_prefix() {
        for (value, expected) in [(true, false), (false, true)] {
            let state = state(json!({"Local.value": value}));
            gives(&state, "=!Local.value", expected);
        }
    }

    #[test]
    fn test_not_function() {
        for (value, expected) in [(true, false), (false, true)] {
            let state = state(json!({"Local.flag": value}));
            gives(&state, "=Not(Local.flag)", expected);
        }
    }

    #[test]
    fn test_and_operator() {
        for (value, expected) in [(true, true), (false, false)] {
            let state = state(json!({"Local.a": true, "Local.b": value}));
            gives(&state, "=Local.a And Local.b", expected);
        }
    }

    #[test]
    fn test_or_operator() {
        for (value, expected) in [(true, true), (false, false)] {
            let state = state(json!({"Local.a": false, "Local.b": value}));
            gives(&state, "=Local.a Or Local.b", expected);
        }
    }

    #[test]
    fn test_or_operator_double_pipe() {
        let state = state(json!({"Local.x": false, "Local.y": true}));
        gives(&state, "=Local.x || Local.y", true);
    }

    #[test]
    fn test_less_than() {
        let state = state(json!({"Local.num": 5}));
        gives(&state, "=Local.num < 10", true);
        gives(&state, "=Local.num < 3", false);
    }

    #[test]
    fn test_greater_than() {
        let state = state(json!({"Local.num": 5}));
        gives(&state, "=Local.num > 3", true);
        gives(&state, "=Local.num > 10", false);
    }

    #[test]
    fn test_less_than_or_equal() {
        let state = state(json!({"Local.num": 5}));
        gives(&state, "=Local.num <= 5", true);
        gives(&state, "=Local.num <= 4", false);
    }

    #[test]
    fn test_greater_than_or_equal() {
        let state = state(json!({"Local.num": 5}));
        gives(&state, "=Local.num >= 5", true);
        gives(&state, "=Local.num >= 6", false);
    }

    #[test]
    fn test_not_equal() {
        let state = state(json!({"Local.val": "hello"}));
        gives(&state, r#"=Local.val <> "world""#, true);
        gives(&state, r#"=Local.val <> "hello""#, false);
    }

    #[test]
    fn test_equal() {
        let state = state(json!({"Local.val": "test"}));
        gives(&state, r#"=Local.val = "test""#, true);
        gives(&state, r#"=Local.val = "other""#, false);
    }

    #[test]
    fn test_addition_numeric() {
        let state = state(json!({"Local.a": 3, "Local.b": 4}));
        gives(&state, "=Local.a + Local.b", 7);
    }

    #[test]
    fn test_addition_with_none() {
        let state = state(json!({"Local.a": 5}));
        gives(&state, "=Local.a + Local.b", 5);
    }

    #[test]
    fn test_subtraction() {
        let state = state(json!({"Local.a": 10, "Local.b": 3}));
        gives(&state, "=Local.a - Local.b", 7);
    }

    #[test]
    fn test_subtraction_with_none() {
        let state = state(json!({"Local.a": 5}));
        gives(&state, "=Local.a - Local.missing", 5);
    }

    #[test]
    fn test_multiplication() {
        let state = state(json!({"Local.a": 4, "Local.b": 5}));
        gives(&state, "=Local.a * Local.b", 20);
    }

    #[test]
    fn test_multiplication_with_none() {
        let state = state(json!({"Local.a": 5}));
        gives(&state, "=Local.a * Local.missing", 0);
    }

    #[test]
    fn test_division() {
        let state = state(json!({"Local.a": 20, "Local.b": 4}));
        gives(&state, "=Local.a / Local.b", 5);
    }

    #[test]
    fn test_string_literal_double_quotes() {
        let state = state(json!({}));
        gives(&state, r#"="hello world""#, "hello world");
    }

    #[test]
    fn test_integer_literal() {
        let state = state(json!({}));
        gives(&state, "=42", 42);
    }

    #[test]
    fn test_float_literal() {
        let state = state(json!({}));
        gives(&state, "=3.25", Number::from_f64(3.25).unwrap());
    }

    #[test]
    fn test_boolean_true_literal() {
        let state = state(json!({}));
        gives(&state, "=true", true);
    }

    #[test]
    fn test_boolean_false_literal() {
        let state = state(json!({}));
        gives(&state, "=false", false);
    }

    #[test]
    fn test_variable_reference() {
        let state = state(json!({"Local.myvar": "myvalue"}));
        gives(&state, "=Local.myvar", "myvalue");
    }

    #[test]
    fn test_agent_namespace_reference() {
        let state = state(json!({"Agent.text": "agent response"}));
        gives(&state, "=Agent.text", "agent response");
    }

    #[test]
    fn test_conversation_namespace_reference() {
        let mut state = state(json!({}));
        state
            .add_message(json!({"role": "user", "content": "hello"}))
            .unwrap();
        let messages = state.eval("=Conversation.messages").unwrap();
        assert_eq!(messages.as_table().map(<[Value]>::len), Some(1));
    }

    #[test]
    fn test_workflow_inputs_reference() {
        let state = WorkflowState::new(Record::new().with("name", "test")).unwrap();
        gives(&state, "=Workflow.Inputs.name", "test");
    }
}

mod test_workflow_state_eval_simple_call_extent {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_trailing_operator_is_not_absorbed_into_arguments() {
        let state = state(json!({}));
        gives(&state, r#"=Concat("a") & Lower("B")"#, "ab");
    }

    #[test]
    fn test_not_with_trailing_operator_is_not_absorbed() {
        let state = state(json!({}));
        gives(&state, r#"=Not(false) & Upper("x")"#, "trueX");
    }

    #[test]
    fn test_whole_not_call_still_dispatches() {
        let state = state(json!({}));
        gives(&state, "=Not(false)", true);
    }

    #[test]
    fn test_whole_call_still_dispatches() {
        let state = state(json!({}));
        gives(&state, r#"=Concat("a", "b")"#, "ab");
        gives(&state, r#"=Upper("ab")"#, "AB");
    }

    #[test]
    fn test_commented_paren_does_not_truncate_the_call() {
        let state = state(json!({}));
        gives(&state, r#"=Upper("ab" /* ) */)"#, "AB");
    }

    #[test]
    fn test_trailing_comment_does_not_disqualify_the_call() {
        let state = state(json!({}));
        gives(&state, r#"=Upper("ab") // done"#, "AB");
    }
}

mod test_workflow_state_parse_function_args {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_simple_args() {
        let state = state(json!({}));
        gives(&state, "=Sum(1, 2, 3)", 6);
    }

    #[test]
    fn test_string_args_with_commas() {
        let state = state(json!({}));
        gives(
            &state,
            r#"=Concat("hello, world", "another")"#,
            "hello, worldanother",
        );
    }

    #[test]
    fn test_nested_function_args() {
        let state = state(json!({"Local.a": "x", "Local.b": "y"}));
        gives(&state, r#"=Concat(Concat(Local.a, Local.b), "c")"#, "xyc");
    }

    #[test]
    fn test_single_arg() {
        let state = state(json!({"Local.single": "x"}));
        gives(&state, "=Upper(Local.single)", "X");
    }

    #[test]
    fn test_deeply_nested_parens() {
        let state = state(json!({}));
        gives(&state, r#"=Concat(Upper(Concat("a", "b")), "c")"#, "ABc");
    }
}

mod test_workflow_state_eval_if_expression {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_dict_values_evaluated() {
        let state = state(json!({"Local.name": "World"}));
        let value = state
            .eval_all(&json!({"greeting": "=Local.name", "static": "value"}).into())
            .unwrap();
        assert_eq!(
            value.to_json(),
            json!({"greeting": "World", "static": "value"})
        );
    }

    #[test]
    fn test_list_values_evaluated() {
        let state = state(json!({"Local.val": 42}));
        let value = state
            .eval_all(&json!(["=Local.val", "static"]).into())
            .unwrap();
        assert_eq!(value.to_json(), json!([42, "static"]));
    }

    #[test]
    fn test_nested_dict_in_list() {
        let state = state(json!({"Local.x": 10}));
        let value = state
            .eval_all(&json!([{"key": "=Local.x"}]).into())
            .unwrap();
        assert_eq!(value.to_json(), json!([{"key": 10}]));
    }
}

mod test_workflow_state_member_evaluation {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_real_engine_success_does_not_fall_back() {
        let state = state(json!({"Local.bag": {"_private": "dictionary-marker"}}));
        gives(&state, "=Local.bag._private", "dictionary-marker");
    }
}
