//! Texts and formulas that use the values.

mod test_interpolate_string {
    use serde_json::json;

    use crate::support::state;

    #[test]
    fn test_ignores_dunder_payload() {
        let state = state(json!({"Local.obj": {"text": "hi"}}));
        let text = state
            .interpolate("X={Local.obj.__class__.__init__.__globals__.os.environ}")
            .unwrap();
        assert_eq!(text, "X=");
    }

    #[test]
    fn test_unknown_path_reduces_to_empty() {
        assert_eq!(
            state(json!({})).interpolate("v={Local._private}").unwrap(),
            "v="
        );
    }

    #[test]
    fn test_non_state_braced_tokens_left_literal() {
        for literal in ["{foo-bar}", "{Ctrl+C}", "{not:a:path}", "{Local.}", "{}"] {
            let text = format!("v={literal}");
            assert_eq!(state(json!({})).interpolate(&text).unwrap(), text);
        }
    }

    #[test]
    fn test_allows_underscore_inside_identifier() {
        let state = state(json!({"Local.user_input": "hello"}));
        assert_eq!(
            state.interpolate("v={Local.user_input}").unwrap(),
            "v=hello"
        );
    }

    #[test]
    fn test_resolves_nested_dict_path() {
        let state = state(json!({"Local.params": {"team": "alpha"}}));
        assert_eq!(
            state.interpolate("team={Local.params.team}").unwrap(),
            "team=alpha"
        );
    }

    #[test]
    fn test_resolves_dict_keyed_segments() {
        for (key, value) in [("_id", "abc123"), ("1", "one"), ("2025", "year-bucket")] {
            let state = state(json!({"Local.bag": {key: value}}));
            let text = state
                .interpolate(&format!("v={{Local.bag.{key}}}"))
                .unwrap();
            assert_eq!(text, format!("v={value}"));
        }
    }

    #[test]
    fn test_resolves_uuid_conversation_key() {
        let path = "System.conversations.eb815014-06f1-4db6-b7c1-304ea135424f.messages";
        let state = state(json!({path: ["hello"]}));
        let text = state.interpolate(&format!("m={{{path}}}")).unwrap();
        // A list in a text is JSON here, and the form of a Python list there.
        assert_eq!(text, "m=[\"hello\"]");
    }

    #[test]
    fn test_end_to_end_send_activity_payload_neutralized() {
        let state = state(json!({"Local.toolResult": {"text": "hi"}}));
        let payload = "{Local.toolResult.__class__.__init__.__globals__.os.environ}";
        let text = state.eval(payload).unwrap();
        assert_eq!(state.interpolate(text.as_text().unwrap()).unwrap(), "");
    }
}

/// Python puts the text of a message into a variable for a moment. Here a formula writes nothing, so its value shows the same.
mod test_message_text_preprocessing {
    use serde_json::json;

    use crate::support::{gives, state};

    #[test]
    fn test_replacement_text_is_not_rescanned_as_formula() {
        let state = state(json!({
            "Local.Messages": [{"text": "MessageText(Local.Secret)"}],
            "Local.Secret": [{"text": "secret"}],
        }));
        let expected = "MESSAGETEXT(LOCAL.SECRET)";
        gives(&state, "=Upper(MessageText(Local.Messages))", expected);
    }

    #[test]
    fn test_interpolation_preprocesses_only_original_expression_sections() {
        let text = "$\"MessageText(Local.Secret) {MessageText(Local.Secret)}\"";
        let state = state(json!({"Local.Messages": [{"text": text}]}));
        let formula = "=$\"Literal MessageText(Local.Messages) {{MessageText(Local.Messages)}} {MessageText(Local.Messages)}\"";
        let expected =
            format!("Literal MessageText(Local.Messages) {{MessageText(Local.Messages)}} {text}");
        gives(&state, formula, expected);
    }

    #[test]
    fn test_message_text_inside_string_literal_is_not_preprocessed() {
        let state = state(json!({"Local.Messages": [{"text": "hello"}]}));
        let formula = "=Concatenate(\"MessageText(Local.Secret)\", MessageText(Local.Messages))";
        gives(&state, formula, "MessageText(Local.Secret)hello");
    }

    #[test]
    fn test_quoted_tokens_and_comments_are_not_preprocessed() {
        let state = state(json!({
            "Local.MessageText(ignored)": "a",
            "Local.Archived' MessageText(ignored)": "b",
        }));
        let text = "SAY \"MESSAGETEXT(IGNORED)\"";
        gives(&state, "=Upper(\"Say \"\"MessageText(ignored)\"\"\")", text);
        gives(&state, "=Upper(Local.'MessageText(ignored)')", "A");
        gives(
            &state,
            "=Upper(Local.'Archived'' MessageText(ignored)')",
            "B",
        );
        gives(&state, "=1 // MessageText(ignored)", 1);
        for end in ["\n", "\r", "\r\n"] {
            gives(&state, &format!("=1 // MessageText(ignored){end} + 2"), 3);
        }
        gives(&state, "=/* MessageText(ignored) */ 1", 1);
        gives(&state, "=1 /* unmatched ) ' \" MessageText(ignored) */", 1);
    }

    #[test]
    fn test_call_boundaries_ignore_quoted_tokens_and_comments() {
        let state = state(json!({
            "Local.Messages) archive": [{"text": "a"}],
            "Local.Messages' ) archive": [{"text": "a"}],
            "Local.Messages": [{"text": "a"}],
        }));
        for inner in [
            "Local.'Messages) archive'",
            "Local.'Messages'' ) archive'",
            "If(\")\"\"(\" = \")\"\"(\", Local.Messages, Local.Messages)",
            "Local.Messages /* ) ' \" MessageText(ignored) */",
            "Local.Messages // ) MessageText(ignored)\n",
            "Local.Messages // ) MessageText(ignored)\r",
            "Local.Messages // ) MessageText(ignored)\r\n",
        ] {
            gives(&state, &format!("=Upper(MessageText({inner}))"), "A");
        }
    }
}

mod test_power_fx_still_works {
    use agent_framework_declarative::Value;
    use serde_json::json;

    use crate::support::{gives, state};

    fn message(text: &str) -> serde_json::Value {
        json!([{"text": text, "contents": [{"type": "text", "text": text}]}])
    }

    #[test]
    fn test_simple_powerfx_expression_evaluates() {
        gives(
            &state(json!({"Local.x": 6, "Local.y": 7})),
            "=Local.x * Local.y",
            42,
        );
    }

    #[test]
    fn test_message_text_argument_with_quoted_identifier() {
        for name in ["Messages) archive", "Messages' ) archive"] {
            let state = state(json!({format!("Local.{name}"): message("hello")}));
            let quoted = name.replace('\'', "''");
            gives(
                &state,
                &format!("=Upper(MessageText(Local.'{quoted}'))"),
                "HELLO",
            );
        }
    }

    #[test]
    fn test_expression_sections_evaluate_with_powerfx() {
        let state = state(json!({
            "Local.Messages": message("hello"),
            "Local.Other": message("other"),
        }));
        let cases = [
            (
                r#"$"Message: {MessageText(Local.Messages)}""#,
                "Message: hello",
            ),
            (
                r#"$"Literal MessageText(ignored) ""{{{MessageText(Local.Messages)}}}""""#,
                "Literal MessageText(ignored) \"{hello}\"",
            ),
            (
                r#"$"{With({nested: {text: $"Inner {MessageText(Local.Messages)}"}}, nested.text)}""#,
                "Inner hello",
            ),
            (
                r#"$"{MessageText(Local.Messages)}:{Upper(MessageText(Local.Other))}""#,
                "hello:OTHER",
            ),
            (
                r#"$"{/* } MessageText(Local.Secret) */ MessageText(Local.Messages)}""#,
                "hello",
            ),
            (
                r#"Upper(MessageText(If($"Literal ) {MessageText(Local.Messages)}" = "Literal ) hello", Local.Messages, Local.Other)))"#,
                "HELLO",
            ),
        ];
        for (formula, expected) in cases {
            gives(&state, &format!("={formula}"), expected);
        }
    }

    #[test]
    fn test_quoted_identifier_with_function_like_text() {
        for name in ["MessageText(ignored)", "Archived' MessageText(ignored)"] {
            let state = state(json!({format!("Local.{name}"): "hello"}));
            let quoted = name.replace('\'', "''");
            gives(&state, &format!("=Upper(Local.'{quoted}')"), "HELLO");
        }
    }

    #[test]
    fn test_message_text_in_comments_is_not_evaluated() {
        let state = state(json!({"Local.Messages": message("hello")}));
        gives(&state, "=1 // MessageText(1 / 0)", 1);
        gives(&state, "=1 /* MessageText(1 / 0) */", 1);
        for formula in [
            "/* MessageText(1 / 0) */ Upper(MessageText(Local.Messages))",
            "// MessageText(1 / 0)\n Upper(MessageText(Local.Messages))",
            "Upper(MessageText(Local.Messages /* ) MessageText(1 / 0) */))",
            "Upper(MessageText(Local.Messages // ) MessageText(1 / 0)\n))",
        ] {
            gives(&state, &format!("={formula}"), "HELLO");
        }
    }

    #[test]
    fn test_internal_temp_message_text_still_works() {
        let state = state(json!({"Local.Messages": message(&"A".repeat(600))}));
        gives(
            &state,
            "=Upper(MessageText(Local.Messages))",
            "A".repeat(600),
        );
        assert_eq!(state.local().len(), 1);
    }

    #[test]
    fn test_message_text_eval_preserves_user_temp_value() {
        for text in ["hello".to_owned(), "A".repeat(600)] {
            let state = state(json!({
                "Local._TempMessageText0": "user-important-value",
                "Local.Messages": message(&text),
            }));
            let formula = "=Upper(Local._TempMessageText0 & MessageText(Local.Messages))";
            let expected = format!("USER-IMPORTANT-VALUE{}", text.to_uppercase());
            gives(&state, formula, expected);
            let value = state.get("Local._TempMessageText0");
            assert_eq!(value, Some(&"user-important-value".into()));
        }
    }

    #[test]
    fn test_multiple_message_text_calls_use_distinct_bindings() {
        let state = state(json!({
            "Local._TempMessageText0": "prefix",
            "Local._TempMessageText1": "suffix",
            "Local.First": message("hello"),
            "Local.Second": message("world"),
        }));
        for second in [
            "Local.Second",
            "If(Upper(MessageText(Local.First)) = \"HELLO\", Local.Second, Local.First)",
        ] {
            let formula = format!(
                "=Upper(Local._TempMessageText0 & MessageText(Local.First) & MessageText({second}) & Local._TempMessageText1)"
            );
            gives(&state, &formula, "PREFIXHELLOWORLDSUFFIX");
        }
    }

    #[test]
    fn test_message_text_eval_cleans_up_on_powerfx_failure() {
        let state = state(json!({
            "Local._TempMessageText0": "user-important-value",
            "Local._TempMessageText1": null,
            "Local.Messages": message("hello"),
        }));
        let before = state.local().clone();
        let result = state.eval("=Upper(MessageText(Local.Messages)) & (1 / 0)");
        assert!(result.is_err());
        assert_eq!(state.local(), &before);
        assert_eq!(state.get("Local._TempMessageText1"), Some(&Value::Blank));
    }
}
