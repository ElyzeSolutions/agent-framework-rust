//! Python finds the end of a call in the text of a formula. Here the parser knows it, so the value of the formula shows the same.

mod test_whole_call_args {
    use agent_framework_declarative::FormulaErrorKind;
    use serde_json::json;

    use crate::support::{try_value, value};

    #[track_caller]
    fn is_no_formula(formula: &str) {
        let error = try_value(formula, json!({})).unwrap_err();
        assert_eq!(error.kind(), FormulaErrorKind::Syntax, "{formula}: {error}");
    }

    #[test]
    fn test_whole_call_returns_inner_text() {
        assert_eq!(value("Concat(\"a\", \"b\")", json!({})), "ab");
    }

    #[test]
    fn test_trailing_operator_is_not_claimed() {
        assert_eq!(value("Concat(\"a\") & Lower(\"B\")", json!({})), "ab");
        let text = value("MessageText(\"hi\") & Upper(\"there\")", json!({}));
        assert_eq!(text, "hiTHERE");
    }

    #[test]
    fn test_trailing_text_after_closing_paren_is_not_claimed() {
        assert_eq!(value("Concat(\"2\") + 1", json!({})), 3);
    }

    #[test]
    fn test_trailing_string_literal_after_the_call_is_not_claimed() {
        is_no_formula("Concat(\"a\") \"tail\"");
        is_no_formula("Upper(\"x\") /* c */ \"tail\"");
    }

    #[test]
    fn test_name_must_start_the_formula() {
        assert_eq!(value("Lower(\"B\") & Concat(\"a\")", json!({})), "ba");
    }

    #[test]
    fn test_nested_same_name_call_is_balanced() {
        assert_eq!(
            value("Concat(Concat(\"a\", \"b\"), \"c\")", json!({})),
            "abc"
        );
    }

    #[test]
    fn test_paren_inside_string_literal_does_not_close_the_call() {
        assert_eq!(value("Concat(\"a)\", \"b\")", json!({})), "a)b");
        let text = value("Concat(\"MessageText(Local.S)\")", json!({}));
        assert_eq!(text, "MessageText(Local.S)");
    }

    #[test]
    fn test_unbalanced_parens_fall_through() {
        is_no_formula("Concat(\"a\"");
    }

    #[test]
    fn test_first_matching_name_wins() {
        assert_eq!(value("Concatenate(\"x\")", json!({})), "x");
        assert_eq!(value("Concat(\"x\")", json!({})), "x");
    }

    #[test]
    fn test_match_is_case_sensitive() {
        let error = try_value("concat(\"a\")", json!({})).unwrap_err();
        assert_eq!(error.kind(), FormulaErrorKind::Function);
    }

    #[test]
    fn test_paren_inside_a_block_comment_does_not_close_the_call() {
        let message = value("UserMessage(\"hi\" /* ) */)", json!({}));
        assert_eq!(message["text"], "hi");
    }

    #[test]
    fn test_paren_inside_a_line_comment_does_not_close_the_call() {
        let message = value("UserMessage(\"hi\" // )\n)", json!({}));
        assert_eq!(message["text"], "hi");
    }

    #[test]
    fn test_trailing_comment_after_the_call_is_trivia() {
        assert_eq!(value("Upper(\"x\") // trailing (", json!({})), "X");
        assert_eq!(value("Upper(\"x\") /* trailing */", json!({})), "X");
    }

    #[test]
    fn test_unterminated_block_comment_falls_through() {
        is_no_formula("Upper(\"x\" /* unterminated");
    }

    #[test]
    fn test_trailing_unterminated_block_comment_falls_through() {
        is_no_formula("Concat(\"a\") /* unterminated");
        is_no_formula("Upper(\"x\") /* unterminated");
    }

    #[test]
    fn test_escaped_quote_inside_a_literal_is_data() {
        assert_eq!(value("Concat(\"a\"\")\", \"b\")", json!({})), "a\")b");
    }

    #[test]
    fn test_paren_inside_an_interpolation_string_does_not_close_the_call() {
        let formula = "UserMessage($\"x {If(true, \")\", \"x\")}\")";
        assert_eq!(value(formula, json!({}))["text"], "x )");
    }
}

mod test_eval_custom_function_extent {
    use agent_framework_declarative::FormulaErrorKind;
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_whole_concat_call_is_still_handled() {
        gives(&state(json!({})), "=Concat(\"a\", \"b\")", "ab");
        gives(&state(json!({})), "=Concatenate(\"a\", \"b\")", "ab");
    }

    #[test]
    fn test_concat_with_trailing_operator_falls_through() {
        gives(&state(json!({})), "=Concat(\"a\") & Lower(\"B\")", "ab");
        gives(
            &state(json!({})),
            "=Concatenate(\"x\") & Upper(\"y\")",
            "xY",
        );
    }

    #[test]
    fn test_message_helpers_with_trailing_operator_fall_through() {
        let state = state(json!({}));
        // A message is a record, so it cannot be joined with a text.
        for formula in [
            "=UserMessage(\"hi\") & \"x\"",
            "=AgentMessage(\"hi\") & \"x\"",
        ] {
            assert!(state.eval(formula).is_err(), "{formula}");
        }
        gives(&state, "=MessageText(\"hi\") & Upper(\"x\")", "hiX");
    }

    #[test]
    fn test_quoted_paren_inside_a_whole_call_is_preserved() {
        gives(&state(json!({})), "=Concat(\"a)\", \"b\")", "a)b");
    }

    #[test]
    fn test_argument_less_call_falls_through() {
        for formula in ["Concat()", "MessageText()"] {
            let error = agent_framework_declarative::Formula::parse(formula).unwrap_err();
            assert_eq!(error.kind(), FormulaErrorKind::Function, "{error}");
        }
    }

    #[test]
    fn test_trailing_comment_does_not_disqualify_the_call() {
        gives(&state(json!({})), "=Concat(\"a\", \"b\") /* done */", "ab");
        gives(&state(json!({})), "=Concat(\"a\", \"b\") // done", "ab");
    }

    #[test]
    fn test_trailing_unterminated_comment_falls_through() {
        let result = state(json!({})).eval("=Concat(\"a\") /* unterminated");
        assert!(result.is_err());
    }

    #[test]
    fn test_trailing_string_literal_falls_through() {
        assert!(state(json!({})).eval("=Concat(\"a\") \"tail\"").is_err());
    }
}
