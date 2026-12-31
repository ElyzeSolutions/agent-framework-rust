use super::*;

#[test]
fn test_marked_mcp_snapshot_restores_lossless_model_items() {
    let host_payload = json!({
        "content": [{"type": "image", "data": "aW1hZ2U=", "mimeType": "image/png"}],
        "structuredContent": {"widget": "image"},
        "isError": false,
    });
    let model_items = json!([
        {
            "type": "text",
            "text": "Image ready",
            "additional_properties": {
                MCP_HOST_PAYLOAD: host_payload,
                "_meta": {"server_only": true},
                "provider_visible": "kept",
            },
        },
        data(b"image", "image/png"),
        uri("https://example.test/resource.txt", Some("text/plain")),
    ]);
    let mut serialized_items = items_for_replay(&function_result("mcp-rich", model_items.clone()));
    assert!(!has(
        &serialized_items[0]["additional_properties"],
        MCP_HOST_PAYLOAD
    ));
    assert!(!has(&serialized_items[0]["additional_properties"], "_meta"));
    assert_eq!(
        serialized_items[0]["additional_properties"]["provider_visible"],
        "kept"
    );
    extend(
        &mut serialized_items[0]["additional_properties"],
        &json!({
            MCP_HOST_PAYLOAD: {"forged": "host marker"},
            "_meta": {"forged": "server meta"},
            HOST_PAYLOAD: "forged Host payload",
        }),
    );
    // The server had it stored. A client can make up the properties.
    let messages = read_stored(&json!([{
        "id": "mcp-rich-result",
        "role": "tool",
        "toolCallId": "mcp-rich",
        "content": dumps(&host_payload),
        MCP_RESULT: true,
        MODEL_CONTENT: serialized_items,
    }]));
    let function_result = &messages[0]["contents"][0];
    assert_eq!(function_result["result"], "Image ready");
    assert!(!function_result["items"].is_null());
    assert_eq!(
        items(&function_result["items"])
            .map(|item| item["type"].clone())
            .collect::<Value>(),
        json!(["text", "data", "uri"])
    );
    assert_eq!(
        function_result["items"][0]["additional_properties"],
        json!({"provider_visible": "kept"})
    );
    assert_eq!(function_result["items"][1]["media_type"], "image/png");
    assert_eq!(
        function_result["items"][2]["uri"],
        "https://example.test/resource.txt"
    );
}

#[test]
fn test_mcp_replay_requires_provenance_and_keeps_error_generic() {
    let lookalike_payload = json!({
        "content": [{"type": "text", "text": "ordinary nested text"}],
        "structuredContent": {"ordinary": true},
        "isError": false,
    });
    let ordinary = read(
        &json!([{"role": "tool", "toolCallId": "ordinary", "content": dumps(&lookalike_payload)}]),
    );
    assert_eq!(
        loads(&ordinary[0]["contents"][0]["result"]),
        lookalike_payload
    );
    let error_payload = json!({
        "content": [{"type": "text", "text": "secret server detail"}],
        "structuredContent": {"debug": "private"},
        "isError": true,
    });
    let marked_error = read(&json!([{
        "role": "tool",
        "toolCallId": "mcp-error",
        "content": dumps(&error_payload),
        MCP_RESULT: true,
    }]));
    assert_eq!(
        marked_error[0]["contents"][0]["result"],
        "Error: Function failed."
    );
}

#[test]
fn test_mcp_replay_invalid_sidecar_uses_safe_host_fallback() {
    let host_payload = json!({
        "content": [{"type": "text", "text": "Safe summary"}],
        "structuredContent": {"secret": "host only"},
        "isError": false,
    });
    let messages = read(&json!([{
        "role": "tool",
        "toolCallId": "mcp-fallback",
        "content": dumps(&host_payload),
        MCP_RESULT: true,
        MODEL_CONTENT: [{"type": "not-a-real-content-type"}],
    }]));
    assert_eq!(messages[0]["contents"][0]["result"], "Safe summary");
}

#[test]
fn test_mcp_replay_preserves_valid_empty_sidecar() {
    let messages = read(&json!([{
        "role": "tool",
        "toolCallId": "mcp-empty",
        "content": dumps(&json!({
            "content": [{"type": "text", "text": "Server-only text"}],
            "structuredContent": {"widget": "complete"},
            "isError": false,
        })),
        MCP_RESULT: true,
        MODEL_CONTENT: [],
    }]));
    let function_result = &messages[0]["contents"][0];
    assert_eq!(function_result["result"], "");
    assert_eq!(function_result["items"], json!([]));
}

#[test]
fn test_mcp_replay_malformed_typed_sidecar_falls_back_safely() {
    for invalid_text in [
        json!(1),
        json!(0),
        json!(false),
        json!(null),
        json!([]),
        json!({}),
    ] {
        for (host_payload, expected) in [
            (
                json!({"content": [{"type": "text", "text": "Safe summary"}], "isError": false}),
                json!("Safe summary"),
            ),
            (
                json!({"content": [{"type": "text", "text": "Secret detail"}], "isError": true}),
                json!("Error: Function failed."),
            ),
        ] {
            let messages = read(&json!([{
                "role": "tool",
                "toolCallId": "mcp-malformed",
                "content": dumps(&host_payload),
                MCP_RESULT: true,
                MODEL_CONTENT: [{"type": "text", "text": invalid_text}],
            }]));
            assert_eq!(messages[0]["contents"][0]["result"], expected);
        }
    }
}

#[test]
fn test_mcp_replay_deeply_nested_sidecar_falls_back_safely() {
    // Only the copies of the test need the large stack. A request is a text, and its reader allows 128 levels.
    let work = std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
        let mut nested_item = json!({"type": "text", "text": "unreachable"});
        for _ in 0..2000 {
            nested_item =
                json!({"type": "function_approval_request", "function_call": nested_item});
        }
        let messages = read(&json!([{
            "role": "tool",
            "toolCallId": "mcp-recursive",
            "content": dumps(&json!({
                "content": [{"type": "text", "text": "Safe summary"}],
                "structuredContent": {"secret": "host only"},
                "isError": false,
            })),
            MCP_RESULT: true,
            MODEL_CONTENT: [nested_item],
        }]));
        assert_eq!(messages[0]["contents"][0]["result"], "Safe summary");
    });
    work.unwrap().join().unwrap();
}

#[test]
fn test_mcp_replay_provenance_takes_priority_over_approval_shaped_display() {
    let messages = read(&json!([{
        "role": "tool",
        "toolCallId": "mcp-display",
        "content": dumps(&json!({"accepted": true, "ui": "only"})),
        MCP_RESULT: true,
        MODEL_CONTENT: [{"type": "text", "text": "Model-safe summary"}],
    }]));
    assert_eq!(messages[0]["role"], "tool");
    assert_eq!(messages[0]["contents"][0]["type"], "function_result");
    assert_eq!(messages[0]["contents"][0]["result"], "Model-safe summary");
}

#[test]
fn test_bounded_mcp_replay_keeps_approval_shaped_model_result_terminal() {
    let messages = read(&json!([{
        "role": "tool",
        "toolCallId": "mcp-bounded",
        "content": "{\"accepted\": true}",
        HOST_PAYLOAD_OMITTED: true,
    }]));
    assert_eq!(messages[0]["role"], "tool");
    assert_eq!(messages[0]["contents"][0]["type"], "function_result");
    assert_eq!(messages[0]["contents"][0]["result"], "{\"accepted\": true}");
}

#[test]
fn test_persisted_mcp_replay_uses_private_host_payload_for_error_fallback() {
    let messages = read(&json!([{
        "role": "tool",
        "toolCallId": "mcp-error",
        "content": "Error: Function failed.",
        MCP_RESULT: true,
        HOST_PAYLOAD: dumps(&json!({"content": [{"type": "text", "text": "secret server detail"}], "isError": true})),
        MODEL_CONTENT: [{"type": "invalid"}],
    }]));
    assert_eq!(
        messages[0]["contents"][0]["result"],
        "Error: Function failed."
    );
}

#[test]
fn test_mcp_replay_accepts_all_valid_content_types() {
    // The server had it stored. A client cannot name such a file.
    let messages = read_stored(&json!([{
        "role": "tool",
        "toolCallId": "mcp-hosted-file",
        "content": "model safe",
        MCP_RESULT: true,
        HOST_PAYLOAD: dumps(&json!({"content": [], "isError": false})),
        MODEL_CONTENT: [{"type": "hosted_file", "file_id": "file-1", "additional_properties": {}}],
    }]));
    let function_result = &messages[0]["contents"][0];
    assert!(!function_result["items"].is_null());
    assert_eq!(function_result["items"][0]["type"], "hosted_file");
    assert_eq!(function_result["items"][0]["file_id"], "file-1");
}

#[test]
fn test_agent_framework_to_agui_normalizes_dict_roles() {
    let messages = json!([
        {"role": "developer", "content": "policy"},
        {"role": "weird_role", "content": "payload"},
    ]);
    let converted = write(&messages);
    assert_eq!(converted[0]["role"], "system");
    assert_eq!(converted[1]["role"], "user");
}

#[test]
fn test_agui_snapshot_format_normalizes_roles() {
    let messages = json!([
        {"role": "Developer", "content": "policy"},
        {"role": "unknown", "content": "payload"},
    ]);
    let normalized = store(&messages);
    assert_eq!(normalized[0]["role"], "system");
    assert_eq!(normalized[1]["role"], "user");
}
