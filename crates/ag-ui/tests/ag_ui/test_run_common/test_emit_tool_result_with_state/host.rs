use agent_framework_ag_ui::{EventWriter, TOOL_RESULT_DISPLAY};

use super::super::super::support::*;

/// The messages of the snapshot when the parts for the screen can have this size.
fn bounded(messages: &Value, limit: usize) -> Value {
    let flow = Flow(EventWriter::new().screen_limit(limit));
    flow.snapshot(messages)["messages"].clone()
}

#[test]
fn test_mcp_host_payload_has_live_snapshot_and_approval_parity() {
    let host_payload = json!({
        "content": [{"type": "text", "text": "Summary"}],
        "structuredContent": {"image_url": "https://example.test/widget.png"},
        "isError": false,
    });
    let tool_return = json!({
        "type": "text",
        "text": "Summary",
        "additional_properties": {
            MCP_HOST_PAYLOAD: {"structuredContent": {"stale": "legacy item marker"}},
            "_meta": {"server": "model-visible-before-sidecar"},
        },
    });
    let content = joined(&[
        function_result("mcp-1", json!([tool_return])),
        json!({"additional_properties": {MCP_HOST_PAYLOAD: host_payload}}),
    ]);
    let mut flow = Flow::new();
    let events = flow.emit(&content);
    let result_event = of_type(&events, "TOOL_CALL_RESULT")[0].clone();
    let snapshot = flow.snapshot(&json!([]));
    let snapshot_message = last(&snapshot["messages"]).clone();
    assert_eq!(content["result"], "Summary");
    assert_eq!(loads(&result_event["content"]), host_payload);
    assert_eq!(loads(&snapshot_message["content"]), host_payload);
    assert_eq!(snapshot_message[MCP_RESULT], true);
    assert_eq!(
        snapshot_message[MODEL_CONTENT],
        json!([{"type": "text", "text": "Summary"}])
    );
    assert_eq!(last(&flow.results())["content"], "Summary");
    assert_eq!(loads(&last(&flow.results())[HOST_PAYLOAD]), host_payload);
}

#[test]
fn test_empty_mcp_model_projection_remains_empty_across_live_snapshot_and_approval() {
    let host_payload = json!({
        "content": [{"type": "text", "text": "Server-only text"}],
        "structuredContent": {"widget": "complete"},
        "isError": false,
    });
    let content = joined(&[
        function_result("mcp-empty", json!([])),
        json!({"additional_properties": {MCP_HOST_PAYLOAD: host_payload}}),
    ]);
    let mut flow = Flow::new();
    let result_event = of_type(&flow.emit(&content), "TOOL_CALL_RESULT")[0].clone();
    let snapshot = last(&flow.snapshot(&json!([]))["messages"]).clone();
    assert_eq!(result_event[MODEL_CONTENT], json!([]));
    assert_eq!(last(&flow.results())["content"], "");
    assert_eq!(last(&flow.results())[MODEL_CONTENT], json!([]));
    assert_eq!(loads(&snapshot["content"]), host_payload);
    assert_eq!(snapshot[MODEL_CONTENT], json!([]));
    assert_eq!(
        Flow::new().messages(&json!([last(&flow.results())]))[0]["content"],
        ""
    );
}

#[test]
fn test_explicit_display_payload_wins_over_mcp_host_projection() {
    let host_payload = json!({
        "content": [{"type": "text", "text": "Summary"}],
        "structuredContent": {"source": "mcp"},
        "isError": false,
    });
    let display_payload = json!({"source": "application", "rows": [1, 2]});
    let tool_return = json!({
        "type": "text",
        "text": "Summary",
        "additional_properties": {TOOL_RESULT_DISPLAY: display_payload},
    });
    let content = joined(&[
        function_result("mcp-display", json!([tool_return])),
        json!({"additional_properties": {MCP_HOST_PAYLOAD: host_payload}}),
    ]);
    let mut flow = Flow::new();
    let result_event = of_type(&flow.emit(&content), "TOOL_CALL_RESULT")[0].clone();
    assert_eq!(loads(&result_event["content"]), display_payload);
    assert_eq!(last(&flow.results())["content"], "Summary");
    assert_eq!(loads(&last(&flow.results())[HOST_PAYLOAD]), display_payload);
    assert_eq!(content["result"], "Summary");
}

#[test]
fn test_complete_snapshot_bounds_host_and_sidecar_bytes() {
    let host_contents = (0..2)
        .map(|index| dumps(&json!({"structuredContent": {"index": index, "data": "x".repeat(40)}})))
        .collect::<Value>();
    let messages = (0..2)
        .map(|index| {
            json!({
                "id": format!("result-{index}"),
                "role": "tool",
                "toolCallId": format!("mcp-{index}"),
                "content": format!("Summary {index}"),
                MCP_RESULT: true,
                HOST_PAYLOAD: host_contents[index],
                MODEL_CONTENT: [{
                    "type": "text",
                    "text": format!("Summary {index}"),
                    "additional_properties": {"provider": "visible"},
                }],
            })
        })
        .collect::<Value>();
    let newest_size = payload_size(&messages[1]);
    assert!(newest_size < items(&messages).map(payload_size).sum());
    let bounded = bounded(&messages, newest_size);
    assert_eq!(bounded[0]["content"], "Summary 0");
    assert_eq!(bounded[0][HOST_PAYLOAD_OMITTED], true);
    assert!(!has(&bounded[0], MCP_RESULT));
    assert!(!has(&bounded[0], MODEL_CONTENT));
    assert_eq!(bounded[1]["content"], host_contents[1]);
    assert!(!has(&bounded[1], HOST_PAYLOAD));
    assert_eq!(bounded[1][MODEL_CONTENT], messages[1][MODEL_CONTENT]);
    assert_eq!(payload_size(&bounded[1]), newest_size);
}

#[test]
fn test_complete_snapshot_charges_non_string_host_payloads() {
    let host_payloads = json!([
        {"structuredContent": {"index": 0, "data": "x".repeat(80)}},
        [{
            "type": "resource",
            "resource": {"uri": "https://example.test/newest", "text": "y".repeat(80)},
        }],
    ]);
    let messages = items(&host_payloads)
        .enumerate()
        .map(|(index, host_payload)| {
            json!({
                "id": format!("result-{index}"),
                "role": "tool",
                "toolCallId": format!("mcp-{index}"),
                "content": format!("Summary {index}"),
                MCP_RESULT: true,
                HOST_PAYLOAD: host_payload,
                MODEL_CONTENT: [{"type": "text", "text": format!("Summary {index}")}],
            })
        })
        .collect::<Value>();
    let persisted = Flow::new().messages(&messages);
    let newest_size = payload_size(&persisted[1]);
    assert!(payload_size(&messages[0]) > dumps(&messages[0]["content"]).len());
    let bounded = bounded(&messages, newest_size);
    assert_eq!(bounded[0]["content"], "Summary 0");
    assert_eq!(bounded[0][HOST_PAYLOAD_OMITTED], true);
    assert_eq!(loads(&bounded[1]["content"]), host_payloads[1]);
    assert_eq!(payload_size(&bounded[1]), newest_size);
}

#[test]
fn test_persisted_host_history_keeps_canonical_content_model_safe() {
    let message = json!({
        "id": "result",
        "role": "tool",
        "toolCallId": "mcp",
        "content": dumps(&json!({"accepted": true, "structuredContent": {"host": "only"}})),
        MCP_RESULT: true,
        MODEL_CONTENT: [{"type": "text", "text": "{\"accepted\": true}"}],
    });
    let persisted = Flow::new().messages(&json!([message]))[0].clone();
    assert_eq!(persisted["content"], "{\"accepted\": true}");
    assert_eq!(persisted[HOST_PAYLOAD], message["content"]);
}

#[test]
fn test_mcp_replay_serialization_makes_provider_metadata_json_safe() {
    let host_payload = json!({"content": [{"type": "text", "text": "Summary"}], "isError": false});
    let content = joined(&[
        function_result(
            "mcp-provider-object",
            json!([{
                "type": "text",
                "text": "Summary",
                "additional_properties": {"provider_visible": {"value": "kept"}},
            }]),
        ),
        json!({"additional_properties": {MCP_HOST_PAYLOAD: host_payload}}),
    ]);
    let mut flow = Flow::new();
    let result_event = of_type(&flow.emit(&content), "TOOL_CALL_RESULT")[0].clone();
    let serialized_items = result_event[MODEL_CONTENT].clone();
    assert_eq!(
        serialized_items[0]["additional_properties"]["provider_visible"],
        json!({"value": "kept"})
    );
    dumps(&result_event.clone());
    dumps(&last(&flow.results()));
}

#[test]
fn test_older_core_inner_marker_remains_supported() {
    let host_payload =
        json!({"content": [{"type": "text", "text": "Legacy Host"}], "isError": false});
    let content = function_result(
        "mcp-legacy",
        json!([{
            "type": "text",
            "text": "Legacy model",
            "additional_properties": {MCP_HOST_PAYLOAD: host_payload},
        }]),
    );
    let result_event = of_type(&Flow::new().emit(&content), "TOOL_CALL_RESULT")[0].clone();
    assert_eq!(loads(&result_event["content"]), host_payload);
}

#[test]
fn test_approval_merge_preserves_earlier_marked_mcp_snapshot_result() {
    let existing_host = "{\"structuredContent\":{\"widget\":\"earlier\"}}";
    let snapshot_messages = json!([
        {
            "id": "assistant-a",
            "role": "assistant",
            "tool_calls": [{"id": "call-a", "type": "function", "function": {"name": "a", "arguments": "{}"}}],
        },
        {
            "id": "result-a",
            "role": "tool",
            "toolCallId": "call-a",
            "content": "Earlier model result",
            MCP_RESULT: true,
            HOST_PAYLOAD: existing_host,
            MODEL_CONTENT: [{"type": "text", "text": "Earlier model result"}],
        },
        {
            "id": "assistant-b",
            "role": "assistant",
            "tool_calls": [{"id": "call-b", "type": "function", "function": {"name": "b", "arguments": "{}"}}],
        },
        {
            "id": "approval-b",
            "role": "user",
            "content": "",
            "function_approvals": [{"id": "approval-b", "toolCallId": "call-b"}],
        },
    ]);
    let resolved_messages = json!([{
        "role": "tool",
        "contents": [
            function_result("call-a", json!("Earlier model result")),
            function_result("call-b", json!("Approved result")),
        ],
    }]);
    let mut flow = Flow::new();
    flow.emit_all(&resolved_messages[0]["contents"]);
    let snapshot_messages = flow.messages(&snapshot_messages);
    let tool_messages = items(&snapshot_messages)
        .filter(|message| message["role"] == "tool")
        .cloned()
        .collect::<Value>();
    assert_eq!(
        each(&tool_messages, "toolCallId"),
        json!(["call-a", "call-b"])
    );
    assert_eq!(tool_messages[0][MCP_RESULT], true);
    assert_eq!(tool_messages[0][HOST_PAYLOAD], existing_host);
    assert_eq!(tool_messages[1]["content"], "Approved result");
    assert!(!items(&snapshot_messages).any(|message| is_filled(&message["function_approvals"])));
}
