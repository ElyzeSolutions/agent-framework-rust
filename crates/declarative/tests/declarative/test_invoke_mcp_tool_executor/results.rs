mod test_output {
    use agent_framework_core::types::Content;
    use serde_json::json;

    use super::super::run;
    use crate::support::mcp::StubMcp;

    #[tokio::test]
    async fn test_output_result_parses_json_text() {
        let fields = json!({"output": {"result": "Local.Result"}});
        let ran = run(StubMcp::text(r#"{"k":"v","n":1}"#), fields).await;
        assert_eq!(ran.get("Local.Result"), &json!([{"k": "v", "n": 1}]));
    }

    #[tokio::test]
    async fn test_output_result_falls_back_to_raw_text() {
        let fields = json!({"output": {"result": "Local.Result"}});
        let ran = run(StubMcp::text("plain text not json"), fields).await;
        assert_eq!(ran.get("Local.Result"), &json!(["plain text not json"]));
    }

    #[tokio::test]
    async fn test_output_messages_writes_single_tool_role_message() {
        let stub = StubMcp::new(vec![Content::text("hi"), Content::text("there")]);
        let ran = run(stub, json!({"output": {"messages": "Local.Messages"}})).await;
        let message = ran.get("Local.Messages");
        assert_eq!(message["role"], "tool");
        assert_eq!(message["contents"].as_array().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_uri_content_serialised_as_uri_string() {
        let file = Content::uri("https://example.com/file.txt", Some("text/plain")).unwrap();
        let fields = json!({"output": {"result": "Local.Result"}});
        let ran = run(StubMcp::new(vec![file]), fields).await;
        assert_eq!(
            ran.get("Local.Result"),
            &json!(["https://example.com/file.txt"])
        );
    }

    #[tokio::test]
    async fn test_output_path_object_form() {
        let fields = json!({"output": {"result": {"path": "Local.Result"}}});
        let ran = run(StubMcp::text("ok"), fields).await;
        assert_eq!(ran.get("Local.Result"), &json!(["ok"]));
    }
}

mod test_conversation {
    use serde_json::json;

    use super::super::run;
    use crate::support::mcp::StubMcp;

    #[tokio::test]
    async fn test_conversation_id_appends_assistant_message() {
        let fields = json!({"conversationId": "conv-42", "output": {"result": "Local.Result"}});
        let ran = run(StubMcp::text("answer"), fields).await;
        let messages = &ran.get("System.conversations")["conv-42"]["messages"];
        assert_eq!(messages.as_array().unwrap().len(), 1);
        assert_eq!(messages[0]["role"], "assistant");
        assert_eq!(messages[0]["contents"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_empty_conversation_id_does_not_append() {
        let fields = json!({"conversationId": "", "output": {"result": "Local.Result"}});
        let ran = run(StubMcp::text("answer"), fields).await;
        let conversations = ran.get("System.conversations").as_object().unwrap();
        assert!(!conversations.contains_key(""));
        assert!(
            conversations
                .values()
                .all(|one| one["messages"] == json!([]))
        );
    }
}

mod test_error_handling {
    use std::io;

    use agent_framework_core::types::{Error, ErrorKind};
    use agent_framework_declarative::{
        McpToolApprovalRequest, McpToolResult, ToolApprovalResponse,
    };
    use agent_framework_mcp::McpError;
    use serde_json::json;

    use super::super::{fails, flow, run};
    use crate::support::mcp::StubMcp;

    #[tokio::test]
    async fn test_handler_returns_error_result_assigns_error_string() {
        for (error, text) in [
            ("server down", "Error: server down"),
            ("", "Error: MCP tool invocation failed."),
        ] {
            let stub = StubMcp::with(Ok(McpToolResult::failed(error)));
            let fields = json!({"output": {"result": "Local.Result"}});
            let ran = run(stub, fields).await;
            assert_eq!(ran.get("Local.Result"), text);
            assert_eq!(ran.outputs(), [""; 0]);
        }
    }

    #[tokio::test]
    async fn test_handler_exception_fails_workflow() {
        let errors = [
            Error::new(ErrorKind::Other, "connection failed"),
            Error::new(ErrorKind::ToolExecution, "tool failure"),
            Error::other(io::Error::other("dns fail")),
            Error::other(McpError::rpc(-32603, "protocol error")),
        ];
        for error in errors {
            for needs_approval in [false, true] {
                let stub = StubMcp::failing(error.clone());
                let fields = json!({
                    "requireApproval": needs_approval,
                    "output": {"result": "Local.Result"},
                });
                let failure = if needs_approval {
                    let flow = flow(stub.clone(), fields);
                    let ran = flow.run(json!({})).await;
                    let id = ran
                        .requests::<McpToolApprovalRequest>()
                        .remove(0)
                        .request_id;
                    let ran = flow.try_answer(&id, ToolApprovalResponse::approve()).await;
                    ran.err().unwrap()
                } else {
                    fails(stub.clone(), fields).await
                };
                assert!(failure.to_string().contains(&error.to_string()));
                assert_eq!(stub.got().len(), 1);
            }
        }
    }

    #[tokio::test]
    async fn test_unexpected_exception_propagates() {
        let error = fails(StubMcp::failing(Error::other("bad type")), json!({})).await;
        assert!(error.to_string().contains("bad type"), "{error}");
    }
}

mod test_auto_send {
    use serde_json::json;

    use super::super::run;
    use crate::support::mcp::StubMcp;

    #[tokio::test]
    async fn test_auto_send_default_true_yields_output() {
        for output in [
            json!({}),
            json!({"autoSend": null}),
            json!({"autoSend": "yes"}),
        ] {
            let ran = run(StubMcp::text("hello"), json!({"output": output})).await;
            assert_eq!(ran.outputs(), ["hello"]);
        }
    }

    #[tokio::test]
    async fn test_auto_send_false_suppresses_yield() {
        for shown in [json!(false), json!("false"), json!("=1 = 2")] {
            let ran = run(
                StubMcp::text("hello"),
                json!({"output": {"autoSend": shown}}),
            );
            assert_eq!(ran.await.outputs(), [""; 0]);
        }
    }
}

mod test_format_outputs_for_send {
    use agent_framework_core::types::Content;
    use serde_json::{Value, json};

    use super::super::run;
    use crate::support::mcp::StubMcp;

    /// JSON in a text has no spaces here.
    #[tokio::test]
    async fn test_format_outputs_for_send() {
        let cases: [(Value, &[&str]); 12] = [
            (json!([]), &[]),
            (json!(["hello"]), &["hello"]),
            (json!(["a", "b"]), &["a\nb"]),
            (json!([42]), &["42"]),
            (json!([3.25]), &["3.25"]),
            (json!([true]), &["true"]),
            (json!([false]), &["false"]),
            (json!([null]), &["null"]),
            (json!([{"k": "v"}]), &[r#"{"k":"v"}"#]),
            (json!([[1, 2]]), &["[1,2]"]),
            (json!(["hello", 42]), &[r#"["hello",42]"#]),
            (json!([{"a": 1}, {"b": 2}]), &[r#"[{"a":1},{"b":2}]"#]),
        ];
        for (parts, expected) in cases {
            let parts = parts.as_array().unwrap().iter();
            let parts = parts.map(|part| Content::text(part.to_string()));
            let ran = run(StubMcp::new(parts.collect()), json!({})).await;
            assert_eq!(ran.outputs(), expected);
        }
    }
}
