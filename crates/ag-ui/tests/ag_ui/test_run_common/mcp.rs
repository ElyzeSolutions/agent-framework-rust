use agent_framework_ag_ui::TOOL_RESULT_DISPLAY;

use super::super::support::*;

mod test_emit_mcp_tool_result_with_display {
    use super::*;

    #[test]
    fn test_mcp_tool_result_routes_display_payload_to_ui_only() {
        let display_payload =
            json!({"rows": [{"id": 1, "name": "alpha"}, {"id": 2, "name": "beta"}]});
        let content = joined(&[
            mcp_result("mcp_disp", json!("2 rows returned")),
            json!({"additional_properties": {TOOL_RESULT_DISPLAY: display_payload}}),
        ]);
        let mut flow = Flow::new();
        let events = flow.emit(&content);
        let result_events = of_type(&events, "TOOL_CALL_RESULT");
        assert_eq!(len(&result_events), 1);
        assert_eq!(loads(&result_events[0]["content"]), display_payload);
        assert_eq!(last(&flow.results())["content"], "2 rows returned");
    }

    #[test]
    fn test_hosted_mcp_result_uses_complete_host_payload() {
        let host_payload = json!({
            "content": [{"type": "text", "text": "Hosted summary"}],
            "structuredContent": {"rows": [1, 2]},
            "isError": false,
        });
        let content = joined(&[
            mcp_result(
                "mcp-hosted",
                json!([
                    {
                        "type": "text",
                        "text": "Hosted summary",
                        "additional_properties": {"_meta": {"server_only": true}, "provider_visible": "kept"},
                    },
                    data(b"image", "image/png"),
                ]),
            ),
            json!({"additional_properties": {MCP_HOST_PAYLOAD: host_payload}}),
        ]);
        let mut flow = Flow::new();
        let result_event = of_type(&flow.emit(&content), "TOOL_CALL_RESULT")[0].clone();
        assert_eq!(loads(&result_event["content"]), host_payload);
        assert_ne!(last(&flow.results())["content"], result_event["content"]);
        assert_eq!(loads(&last(&flow.results())[HOST_PAYLOAD]), host_payload);
        let model_items = last(&flow.results())[MODEL_CONTENT].clone();
        assert_eq!(
            items(&model_items)
                .map(|item| item["type"].clone())
                .collect::<Value>(),
            json!(["text", "data"])
        );
        assert_eq!(
            model_items[0]["additional_properties"],
            json!({"provider_visible": "kept"})
        );
    }
}
