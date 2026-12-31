mod test_extract_json_from_response {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::{Value, json};

    use crate::support::agents::Scripted;
    use crate::support::flow::Flow;

    /// What the variable for the object gets from this answer of an agent.
    async fn object(text: &str) -> Value {
        let factory = WorkflowFactory::new().shared_agent("agent", Scripted::saying(text));
        let action = json!({
            "kind": "InvokeAzureAgent",
            "agent": "agent",
            "input": "Hello",
            "output": {"responseObject": "Local.object"},
        });
        let flow = Flow::with(factory, json!({"actions": [action]}));
        flow.run(json!({})).await.get("Local.object").clone()
    }

    async fn finds(text: &str, expected: Value) {
        assert_eq!(object(text).await, expected, "{text}");
    }

    /// Without JSON the variable gets the text.
    async fn finds_none(text: &str) {
        finds(text, text.into()).await;
    }

    fn complete() -> Value {
        json!({"status": "complete"})
    }

    #[tokio::test]
    async fn test_pure_json_object() {
        let expected = json!({"TicketId": "123", "Status": "pending"});
        finds(r#"{"TicketId": "123", "Status": "pending"}"#, expected).await;
    }

    #[tokio::test]
    async fn test_pure_json_array() {
        finds(
            r#"["item1", "item2", "item3"]"#,
            json!(["item1", "item2", "item3"]),
        )
        .await;
    }

    #[tokio::test]
    async fn test_json_in_markdown_code_block() {
        let text = "Here's the response:\n```json\n{\"TicketId\": \"456\", \"Summary\": \"Test ticket\"}\n```\n";
        finds(text, json!({"TicketId": "456", "Summary": "Test ticket"})).await;
    }

    #[tokio::test]
    async fn test_json_in_plain_code_block() {
        let text = "The result:\n```\n{\"Status\": \"complete\"}\n```\n";
        finds(text, json!({"Status": "complete"})).await;
    }

    #[tokio::test]
    async fn test_json_with_leading_text() {
        let text = r#"Here is the ticket information: {"TicketId": "789", "Priority": "high"}"#;
        finds(text, json!({"TicketId": "789", "Priority": "high"})).await;
    }

    #[tokio::test]
    async fn test_json_with_trailing_text() {
        let text = r#"{"IsResolved": true, "NeedsTicket": false} That is the status."#;
        finds(text, json!({"IsResolved": true, "NeedsTicket": false})).await;
    }

    #[tokio::test]
    async fn test_nested_json_object() {
        let text = r#"Result: {"outer": {"inner": {"value": 42}}}"#;
        finds(text, json!({"outer": {"inner": {"value": 42}}})).await;
    }

    #[tokio::test]
    async fn test_json_with_array_inside() {
        let text = r#"Data: {"items": ["a", "b", "c"], "count": 3}"#;
        finds(text, json!({"items": ["a", "b", "c"], "count": 3})).await;
    }

    #[tokio::test]
    async fn test_json_with_escaped_quotes() {
        let text = r#"Response: {"message": "He said \"hello\"", "valid": true}"#;
        finds(text, json!({"message": "He said \"hello\"", "valid": true})).await;
    }

    #[tokio::test]
    async fn test_empty_string_returns_none() {
        finds("", Value::Null).await;
    }

    #[tokio::test]
    async fn test_whitespace_only_returns_none() {
        finds("   \n\t  ", Value::Null).await;
    }

    #[tokio::test]
    async fn test_no_json_raises_error() {
        finds_none("This is just plain text with no JSON").await;
    }

    #[tokio::test]
    async fn test_json_with_braces_in_string() {
        let text = r#"Info: {"template": "Hello {name}, your id is {id}"}"#;
        let expected = json!({"template": "Hello {name}, your id is {id}"});
        finds(text, expected).await;
    }

    #[tokio::test]
    async fn test_multiple_json_objects_returns_last() {
        let text = r#"{"TicketId":"TBD","TicketSummary":"partial"}{"TicketId":"75178c95","TicketSummary":"final result"}"#;
        let expected = json!({"TicketId": "75178c95", "TicketSummary": "final result"});
        finds(text, expected).await;
    }

    #[tokio::test]
    async fn test_multiple_json_objects_with_different_schemas() {
        let text = r#"{"IsResolved":false,"NeedsTicket":true}{"TicketId":"abc123","Summary":"Issue logged"}"#;
        finds(
            text,
            json!({"TicketId": "abc123", "Summary": "Issue logged"}),
        )
        .await;
    }

    #[tokio::test]
    async fn test_multiple_json_objects_with_text_between() {
        let text = r#"First: {"status": "pending"} then later: {"status": "complete", "id": 42}"#;
        finds(text, json!({"status": "complete", "id": 42})).await;
    }

    #[tokio::test]
    async fn test_multiple_qualified_code_blocks_returns_last_valid() {
        let text =
            "```json\n{\"status\": \"pending\"}\n```\n```json\n{\"status\": \"complete\"}\n```";
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_invalid_later_qualified_code_block_uses_previous_valid() {
        let text = "```json\n{\"status\": \"complete\"}\n```\n```json\nnot valid JSON\n```";
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_qualified_code_block_takes_precedence_over_plain_block() {
        let text = "```json\n{\"source\": \"qualified\"}\n```\n```\n{\"source\": \"plain\"}\n```";
        finds(text, json!({"source": "qualified"})).await;
    }

    #[tokio::test]
    async fn test_invalid_qualified_code_block_falls_through_to_plain_block() {
        let text = "```json\nnot valid JSON\n```\n```\n{\"source\": \"plain\"}\n```";
        finds(text, json!({"source": "plain"})).await;
    }

    #[tokio::test]
    async fn test_json_scalar_in_qualified_code_block() {
        for scalar in [Value::Null, json!(false), json!(0)] {
            finds(&format!("```json\n{scalar}\n```"), scalar.clone()).await;
        }
    }

    #[tokio::test]
    async fn test_unrecognized_code_block_qualifier_is_not_removed() {
        finds_none("```yaml\nfalse\n```").await;
    }

    #[tokio::test]
    async fn test_inline_json_code_block() {
        finds(r#"Result: ```json{"status": "complete"}```."#, complete()).await;
    }

    #[tokio::test]
    async fn test_inline_json_array_code_block() {
        finds("Result: ```json[1, 2]```.", json!([1, 2])).await;
    }

    #[tokio::test]
    async fn test_json5_scalar_is_not_treated_as_json_qualified() {
        finds_none("```json5```").await;
    }

    #[tokio::test]
    async fn test_nonstandard_json_qualified_object_uses_general_fallback() {
        for qualifier in ["json5", "jsonc"] {
            finds(
                &format!("```{qualifier}\n{{\"status\": \"complete\"}}\n```"),
                complete(),
            )
            .await;
        }
    }

    #[tokio::test]
    async fn test_nonstandard_json_block_does_not_take_qualified_precedence() {
        let text = "```json5\n{\"source\": \"json5\"}\n```\n```\n{\"source\": \"plain\"}\n```";
        finds(text, json!({"source": "plain"})).await;
    }

    #[tokio::test]
    async fn test_json_code_block_with_crlf() {
        let text = "Result:\r\n```json\r\n{\"status\": \"complete\"}\r\n```\r\n";
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_array_with_brackets_and_escapes_in_string() {
        let text = r#"Info: [{"message": "Use [x] and {y}", "path": "C:\\temp"}]"#;
        finds(
            text,
            json!([{"message": "Use [x] and {y}", "path": "C:\\temp"}]),
        )
        .await;
    }

    #[tokio::test]
    async fn test_unterminated_code_block_raises_error() {
        finds_none(&format!("```json\n{}X", " ".repeat(64))).await;
    }

    #[tokio::test]
    async fn test_repeated_unmatched_brackets_raise_error() {
        for bracket in ["{", "["] {
            finds_none(&format!("{}X", bracket.repeat(64))).await;
        }
    }

    #[tokio::test]
    async fn test_valid_json_after_unmatched_outer_bracket() {
        finds(r#"{{"status": "complete"}"#, complete()).await;
    }

    #[tokio::test]
    async fn test_valid_json_after_mismatched_bracket_candidate() {
        finds(
            r#"{"broken": [} then {"status": "complete"} ]}"#,
            complete(),
        )
        .await;
    }

    #[tokio::test]
    async fn test_valid_outer_json_is_preferred_over_crossing_reverse_candidate() {
        finds(r#"{"s": "["}"]"#, json!({"s": "["})).await;
    }

    #[tokio::test]
    async fn test_valid_outer_json_is_preferred_over_nested_candidate() {
        let text = r#"{"mixed": [} {"final": {"nested": 1}} ]}"#;
        finds(text, json!({"final": {"nested": 1}})).await;
    }

    #[tokio::test]
    async fn test_valid_json_after_double_escaped_fragment() {
        finds(
            r#"{\"partial\": true} then {"status": "complete"}"#,
            complete(),
        )
        .await;
    }

    #[tokio::test]
    async fn test_valid_json_after_double_escaped_fenced_fragment() {
        let text = "```json\n{\\\"partial\\\": true}\n```\n{\"status\": \"complete\"}";
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_valid_json_after_brace_in_quoted_explanation() {
        let text = r#"The model said "use { as the opener" before {"status": "complete"}"#;
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_valid_json_after_unterminated_quoted_candidate() {
        finds(
            r#"{"partial: true} then {"status": "complete"}"#,
            complete(),
        )
        .await;
    }

    #[tokio::test]
    async fn test_latest_json_after_valid_and_unterminated_candidates() {
        let text = r#"{"status": "pending"} {"partial: true} then {"status": "complete"}"#;
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_valid_json_after_two_poisoned_candidates() {
        let text = r#"{"mixed": [} {"partial: true} then {"status": "complete"}"#;
        finds(text, complete()).await;
    }

    #[tokio::test]
    async fn test_valid_json_after_many_malformed_candidates() {
        let text = format!("{}{}", "[{}[[".repeat(50), r#"{"final": "value"}"#);
        finds(&text, json!({"final": "value"})).await;
    }

    #[tokio::test]
    async fn test_review_reported_malformed_candidate_sequence() {
        finds(r#"[{}[["{"final": "value"}"#, json!({"final": "value"})).await;
    }

    #[tokio::test]
    async fn test_valid_json_before_nested_malformed_suffix() {
        finds(r#"{"good": 1} [[[[[[[[[[x]]]]]]]]]]"#, json!({"good": 1})).await;
    }

    #[tokio::test]
    async fn test_last_sibling_json_inside_malformed_wrapper() {
        finds(r#"[x {"first": 1} {"last": 2}]"#, json!({"last": 2})).await;
    }

    #[tokio::test]
    async fn test_valid_json_inside_deeply_nested_malformed_wrapper() {
        finds(r#"[[[[x {"final": "value"}]]]]"#, json!({"final": "value"})).await;
    }

    #[tokio::test]
    async fn test_valid_json_between_malformed_prefix_and_suffix() {
        let (open, close) = ("[".repeat(9), "]".repeat(13));
        finds(
            &format!(r#"[[[[x {{"good": 1}} {open}x{close}"#),
            json!({"good": 1}),
        )
        .await;
    }

    #[tokio::test]
    async fn test_rightmost_recovered_json_wins() {
        let text = r#"[[x {"earlier": 1} {"final": "this is the final longer value"}]]"#;
        finds(text, json!({"final": "this is the final longer value"})).await;
    }

    #[tokio::test]
    async fn test_recovered_outer_object_wins_over_nested_object() {
        finds(
            r#"[[x {"final": {"nested": 1}}]]"#,
            json!({"final": {"nested": 1}}),
        )
        .await;
    }

    #[tokio::test]
    async fn test_recovered_outer_array_wins_over_nested_object() {
        finds(r#"[[x [{"nested": 1}]]]"#, json!([{"nested": 1}])).await;
    }
}
