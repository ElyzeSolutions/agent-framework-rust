use agent_framework_ag_ui::run_finished;

use super::super::support::*;

#[test]
fn test_emit_approval_request_populates_interrupt_metadata() {
    let mut flow = Flow::new();
    let function_call = json!({
        "type": "function_call",
        "call_id": "call_123",
        "name": "write_doc",
        "arguments": {"content": "x"},
    });
    let approval_content = json!({
        "type": "function_approval_request",
        "id": "approval_1",
        "function_call": function_call,
    });
    flow.emit(&approval_content);
    assert!(flow.is_waiting());
    assert_eq!(len(&flow.interrupts()), 1);
    assert_eq!(flow.interrupts()[0]["id"], "call_123");
    assert_eq!(flow.interrupts()[0]["reason"], "tool_call");
    assert_eq!(flow.interrupts()[0]["toolCallId"], "call_123");
    assert_eq!(
        flow.interrupts()[0]["message"],
        "Approve running write_doc?"
    );
    let response_schema = flow.interrupts()[0]["responseSchema"].clone();
    assert_eq!(
        response_schema["anyOf"],
        json!([{"required": ["approved"]}, {"required": ["accepted"]}])
    );
    assert_eq!(response_schema["properties"]["approved"]["type"], "boolean");
    assert_eq!(response_schema["properties"]["accepted"]["type"], "boolean");
    assert_eq!(response_schema["properties"]["content"]["type"], "string");
    assert_eq!(
        response_schema["properties"]["editedArgs"]["required"],
        json!(["content"])
    );
    assert_eq!(
        flow.interrupts()[0]["metadata"]["agent_framework"]["type"],
        "function_approval_request"
    );
    assert_eq!(
        flow.interrupts()[0]["metadata"]["agent_framework"]["function_call"],
        json!({"call_id": "call_123", "name": "write_doc", "arguments": {"content": "x"}})
    );
}

#[test]
fn test_emit_local_approval_request_prefers_function_call_occurrence_id() {
    let mut flow = Flow::new();
    let function_call = json!({
        "type": "function_call",
        "call_id": "call_123",
        "name": "write_doc",
        "arguments": {"content": "x"},
        "id": "af-call-occurrence",
    });
    let approval_content = json!({
        "type": "function_approval_request",
        "id": "call_123",
        "function_call": function_call,
    });
    let events = flow.emit(&approval_content);
    let custom_event = items(&events)
        .find(|event| event["type"] == "CUSTOM")
        .unwrap();
    assert_eq!(custom_event["value"]["id"], "af-call-occurrence");
    assert_eq!(flow.interrupts()[0]["id"], "af-call-occurrence");
    assert_eq!(flow.interrupts()[0]["toolCallId"], "call_123");
}

#[test]
fn test_emit_approval_request_normalizes_empty_server_label_for_identity() {
    let mut flow = Flow::new();
    let function_call = json!({
        "type": "function_call",
        "call_id": "provider-call",
        "name": "write_doc",
        "arguments": {"content": "x"},
        "id": "af-call-occurrence",
        "additional_properties": {"server_label": ""},
    });
    let approval_content = json!({
        "type": "function_approval_request",
        "id": "provider-approval-request",
        "function_call": function_call,
    });
    let events = flow.emit(&approval_content);
    let custom_event = items(&events)
        .find(|event| event["name"] == "function_approval_request")
        .unwrap();
    assert_eq!(custom_event["value"]["id"], "af-call-occurrence");
    assert_eq!(flow.interrupts()[0]["id"], "af-call-occurrence");
}

#[test]
fn test_emit_hosted_approval_request_preserves_provider_request_id() {
    let mut flow = Flow::new();
    let function_call = json!({
        "type": "function_call",
        "call_id": "provider-call",
        "name": "hosted_search",
        "arguments": {"query": "x"},
        "id": "af-call-occurrence",
        "additional_properties": {"server_label": "provider"},
    });
    let approval_content = json!({
        "type": "function_approval_request",
        "id": "provider-approval-request",
        "function_call": function_call,
    });
    let events = flow.emit(&approval_content);
    let custom_event = items(&events)
        .find(|event| event["type"] == "CUSTOM")
        .unwrap();
    assert_eq!(custom_event["value"]["id"], "provider-approval-request");
    assert_eq!(flow.interrupts()[0]["id"], "provider-approval-request");
    assert_eq!(flow.interrupts()[0]["toolCallId"], "provider-call");
}

#[test]
fn test_emit_approval_request_reuses_confirmation_message_id_in_snapshot() {
    let mut flow = Flow::new();
    flow.emit(&json!({"type": "text", "text": "Before approval."}));
    let text_message_id = flow.message_id();
    let function_call = json!({
        "type": "function_call",
        "call_id": "call_123",
        "name": "write_doc",
        "arguments": {"content": "x"},
    });
    let approval_content = json!({
        "type": "function_approval_request",
        "id": "approval_1",
        "function_call": function_call,
    });
    let events = flow.emit(&approval_content);
    let confirm_start = items(&events)
        .find(|event| {
            event["type"] == "TOOL_CALL_START" && event["toolCallName"] == "confirm_changes"
        })
        .unwrap();
    let snapshot = flow.snapshot(&json!([]));
    assert_eq!(len(&snapshot["messages"]), 2);
    assert_eq!(
        confirm_start["parentMessageId"],
        snapshot["messages"][1]["id"]
    );
    assert_ne!(confirm_start["parentMessageId"], text_message_id);
}

#[test]
fn test_emit_approval_request_keeps_protocol_fields_when_tool_arguments_use_reserved_names() {
    let mut flow = Flow::new();
    let function_call = json!({
        "type": "function_call",
        "call_id": "call_reserved",
        "name": "write_doc",
        "arguments": {"approved": "draft", "accepted": 1, "editedArgs": {"value": true}},
    });
    let approval_content = json!({
        "type": "function_approval_request",
        "id": "approval_reserved",
        "function_call": function_call,
    });
    flow.emit(&approval_content);
    let mut properties = flow.interrupts()[0]["responseSchema"]["properties"].clone();
    properties["editedArgs"]["required"]
        .as_array_mut()
        .unwrap()
        .sort_by_key(text);
    assert_eq!(properties["approved"]["type"], "boolean");
    assert_eq!(properties["accepted"]["type"], "boolean");
    assert_eq!(
        properties["editedArgs"],
        json!({
            "type": "object",
            "description": "Full replacement of the tool arguments. Not merged.",
            "properties": {
                "approved": {"type": "string"},
                "accepted": {"type": "integer"},
                "editedArgs": {"type": "object", "additionalProperties": true},
            },
            "required": ["accepted", "approved", "editedArgs"],
            "additionalProperties": false,
        })
    );
}

#[test]
fn test_emit_approval_request_accumulates_multiple_interrupts() {
    let mut flow = Flow::new();
    for i in 1..4 {
        let function_call = json!({
            "type": "function_call",
            "call_id": format!("call_{i}"),
            "name": format!("tool_{i}"),
            "arguments": {"arg": format!("value_{i}")},
        });
        let approval_content = json!({
            "type": "function_approval_request",
            "id": format!("approval_{i}"),
            "function_call": function_call,
        });
        flow.emit(&approval_content);
    }
    assert_eq!(len(&flow.interrupts()), 3);
    let interrupt_ids = set(&each(&flow.interrupts(), "id"));
    assert_eq!(interrupt_ids, set(&json!(["call_1", "call_2", "call_3"])));
}

#[test]
fn test_build_run_finished_event_with_interrupt() {
    let event = as_json(run_finished(
        "run-1",
        "thread-1",
        &objects(&json!([{"id": "req_1", "value": {"x": 1}}])),
    ));
    let dumped = event.clone();
    assert_eq!(dumped["runId"], "run-1");
    assert_eq!(dumped["threadId"], "thread-1");
    assert!(!has(&dumped, "interrupt"));
    assert_eq!(dumped["outcome"]["type"], "interrupt");
    assert_eq!(dumped["outcome"]["interrupts"][0]["id"], "req_1");
    assert_eq!(
        dumped["outcome"]["interrupts"][0]["metadata"]["agent_framework"]["value"],
        json!({"x": 1})
    );
}

#[test]
fn test_extract_resume_payload_prefers_top_level_resume() {
    let payload = json!({
        "resume": {"interrupts": [{"id": "req_1", "value": "approved"}]},
        "forwarded_props": {"command": {"resume": "ignored"}},
    });
    let result = resume_of(&payload);
    assert_eq!(
        result,
        json!({"interrupts": [{"id": "req_1", "value": "approved"}]})
    );
}

#[test]
fn test_extract_resume_payload_reads_forwarded_command_resume() {
    let payload = json!({
        "forwarded_props": {
            "command": {
                "resume": "{\"airline\":\"KLM\",\"departure\":\"Amsterdam (AMS)\",\"arrival\":\"San Francisco (SFO)\"}",
            },
        },
    });
    let result = resume_of(&payload);
    assert!(result.is_string());
    assert!(has(&result, "KLM"));
}
