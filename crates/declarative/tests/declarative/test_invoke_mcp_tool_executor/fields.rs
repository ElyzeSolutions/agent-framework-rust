mod test_builder_enforcement {
    use agent_framework_declarative::WorkflowFactory;
    use serde_json::json;

    use super::super::{definition, factory};
    use crate::support::mcp::StubMcp;

    #[test]
    fn test_missing_handler_raises_at_build_time() {
        let workflow = WorkflowFactory::new().workflow_from_value(&definition(json!({})).into());
        let error = workflow.unwrap_err().to_string();
        assert!(error.contains("InvokeMcpTool"), "{error}");
        assert!(error.contains("mcp_tool_handler"), "{error}");
    }

    /// The error of a definition without this field.
    fn without(field: &str) -> String {
        let mut definition = definition(json!({}));
        let action = definition["actions"][0].as_object_mut().unwrap();
        action.remove(field).unwrap();
        let workflow = factory(StubMcp::text("")).workflow_from_value(&definition.into());
        workflow.unwrap_err().to_string()
    }

    #[test]
    fn test_missing_server_url_fails_validation() {
        assert!(without("serverUrl").contains("serverUrl"));
    }

    #[test]
    fn test_missing_tool_name_fails_validation() {
        assert!(without("toolName").contains("toolName"));
    }
}

mod test_field_forwarding {
    use agent_framework_declarative::McpToolInvocation;
    use serde_json::{Value, json};

    use super::super::{URL, run};
    use crate::support::http::pairs;
    use crate::support::mcp::StubMcp;

    #[tokio::test]
    async fn test_basic_invocation_forwards_required_fields() {
        let stub = StubMcp::text("hello");
        run(stub.clone(), json!({})).await;
        assert_eq!(stub.one(), McpToolInvocation::new(URL, "search"));
    }

    #[tokio::test]
    async fn test_arguments_evaluated_and_preserves_none() {
        let stub = StubMcp::text("hello");
        let arguments =
            json!({"query": "weather today", "limit": "=2 + 3", "fresh": true, "missing": null});
        run(stub.clone(), json!({"arguments": arguments})).await;
        assert_eq!(
            Value::Object(stub.one().arguments),
            json!({"query": "weather today", "limit": 5, "fresh": true, "missing": null})
        );
    }

    #[tokio::test]
    async fn test_headers_drop_empty_values() {
        let stub = StubMcp::text("hello");
        let headers = json!({
            "Authorization": "Bearer token-123",
            "X-Trace": "trace-id",
            "X-Empty": "",
        });
        run(stub.clone(), json!({"headers": headers})).await;
        let mut sent = stub.one().headers;
        sent.sort();
        assert_eq!(
            sent,
            pairs(&[
                ("Authorization", "Bearer token-123"),
                ("X-Trace", "trace-id")
            ])
        );
    }

    #[tokio::test]
    async fn test_server_label_and_connection_name_forwarded() {
        let stub = StubMcp::text("hello");
        let fields = json!({"serverLabel": "docs-mcp", "connection": {"name": "azure-conn"}});
        run(stub.clone(), fields).await;
        assert_eq!(stub.one().server_label.as_deref(), Some("docs-mcp"));
        assert_eq!(stub.one().connection_name.as_deref(), Some("azure-conn"));
    }
}
