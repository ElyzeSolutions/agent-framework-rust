//! Functions, numbers and long texts in formulas.

mod test_power_fx_functions_coverage {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_eval_lower_upper_functions() {
        let state = state(json!({"Local.text": "Hello World"}));
        gives(&state, "=Lower(Local.text)", "hello world");
        gives(&state, "=Upper(Local.text)", "HELLO WORLD");
    }

    #[test]
    fn test_eval_if_function() {
        let mut state = state(json!({"Local.flag": true}));
        gives(&state, "=If(Local.flag, \"yes\", \"no\")", "yes");
        state.set("Local.flag", false).unwrap();
        gives(&state, "=If(Local.flag, \"yes\", \"no\")", "no");
    }

    #[test]
    fn test_eval_not_function() {
        gives(
            &state(json!({"Local.flag": true})),
            "=Not(Local.flag)",
            false,
        );
    }

    #[test]
    fn test_eval_and_or_functions() {
        let state = state(json!({"Local.a": true, "Local.b": false}));
        gives(&state, "=And(Local.a, Local.b)", false);
        gives(&state, "=Or(Local.a, Local.b)", true);
    }
}

mod test_expression_edge_cases {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_division_with_valid_values() {
        let state = state(json!({"Local.x": 10, "Local.y": 4}));
        assert_eq!(state.eval("=Local.x / Local.y").unwrap().to_json(), 2.5);
    }

    #[test]
    fn test_multiplication_normal() {
        gives(
            &state(json!({"Local.x": 6, "Local.y": 7})),
            "=Local.x * Local.y",
            42,
        );
    }
}

mod test_long_message_text_handling {
    use agent_framework_declarative::WorkflowState;
    use serde_json::json;

    use crate::support::{gives, state};

    fn with_message(text: &str) -> WorkflowState {
        let contents = json!([{"type": "text", "text": text}]);
        state(json!({"Local.Messages": [{"text": text, "contents": contents}]}))
    }

    const FINDS: &str = "=!IsBlank(Find(\"CONGRATULATIONS\", Upper(MessageText(Local.Messages))))";

    #[test]
    fn test_short_message_text_round_trips_without_residual_temp_state() {
        let state = with_message("Hello world");
        let before = state.to_json();
        gives(&state, "=Upper(MessageText(Local.Messages))", "HELLO WORLD");
        assert_eq!(state.to_json(), before);
    }

    #[test]
    fn test_long_message_text_stored_in_temp_variable() {
        let state = with_message(&"a".repeat(600));
        let before = state.to_json();
        gives(
            &state,
            "=Upper(MessageText(Local.Messages))",
            "A".repeat(600),
        );
        assert_eq!(state.to_json(), before);
    }

    #[test]
    fn test_find_with_long_message_text() {
        let text = format!("{}CONGRATULATIONS{}", "X".repeat(550), "Y".repeat(50));
        gives(&with_message(&text), FINDS, true);
    }

    #[test]
    fn test_find_without_keyword_in_long_text() {
        gives(&with_message(&"X".repeat(600)), FINDS, false);
    }
}
