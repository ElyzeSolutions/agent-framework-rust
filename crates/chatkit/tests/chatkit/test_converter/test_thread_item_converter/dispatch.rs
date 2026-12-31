use super::*;

#[tokio::test]
async fn test_to_agent_input_dispatches_supported_variants() {
    let step = json!({"type": "custom", "title": "Step", "content": "Done"});
    let analysis = json!({"type": "custom", "title": "Analysis", "content": "Completed"});
    let said = json!({"type": "output_text", "text": "Assistant", "annotations": []});
    let kinds = [
        json!({"type": "assistant_message", "content": [said]}),
        json!({
            "type": "client_tool_call",
            "status": "completed",
            "call_id": "dispatch_call",
            "name": "search",
            "arguments": {"query": "docs"},
            "output": {"result": "ok"},
        }),
        json!({"type": "end_of_turn"}),
        json!({"type": "widget", "id": "widget_dispatch", "widget": {"type": "Card", "children": []}}),
        json!({"type": "workflow", "workflow": {"type": "custom", "tasks": [step]}}),
        json!({"type": "task", "task": analysis}),
        json!({"type": "hidden_context_item", "content": "secret"}),
        json!({"type": "sdk_hidden_context", "content": "sdk secret"}),
        json!({"type": "generated_image"}),
        json!({"type": "structured_input", "inputs": []}),
        json!({"type": "of_a_newer_version"}),
    ];
    let items = kinds.into_iter().map(|mut fields| {
        let id = fields["id"].as_str().unwrap_or("item").to_owned();
        fields["id"] = json!(id);
        fields["thread_id"] = json!("thread_1");
        fields["created_at"] = json!("2026-01-02T03:04:05Z");
        serde_json::from_value(fields).unwrap()
    });
    let messages = convert(&items.collect::<Vec<ThreadItem>>()).await;

    let roles: Vec<_> = messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    let expected = [
        "assistant",
        "assistant",
        "tool",
        "user",
        "user",
        "user",
        "system",
        "system",
        "user",
    ];
    assert_eq!(roles, expected);
    let texts = texts(&messages);
    assert_eq!(texts[0], "Assistant");
    let ContentKind::FunctionResult(result) = &messages[2].contents[0].kind else {
        panic!("not a result: {messages:?}");
    };
    assert_eq!(result.text(), r#"{"result":"ok"}"#);
    assert!(texts[3].contains("widget_dispatch"));
    assert!(texts[4].contains("Step: Done"));
    assert!(texts[5].contains("Analysis: Completed"));
    assert_eq!(texts[6], "<HIDDEN_CONTEXT>secret</HIDDEN_CONTEXT>");
    assert_eq!(texts[7], "<HIDDEN_CONTEXT>sdk secret</HIDDEN_CONTEXT>");
    let expected = "A structured input request was displayed to the user with the following status: pending\n\
                    <StructuredInput>\n\n</StructuredInput>";
    assert_eq!(texts[8], expected);
}
