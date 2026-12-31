//! What an answer keeps on its way into the state and back.

use agent_framework_core::types::AgentResponse;
use agent_framework_durable::state::StoredResponse;
use serde_json::{Value, json};

use crate::state::{finished, map, noon, read};

/// A result of a tool. `None`: the field is missing.
fn wire(result: Option<Value>) -> Value {
    let mut content = json!({"$type": "functionResult", "callId": "call"});
    if let Some(result) = result {
        content["result"] = result;
    }
    json!({"messages": [{"role": "tool", "contents": [content]}]})
}

#[test]
fn test_shared_content_presence_survives_actual_json_task_returns() {
    for result in [
        None,
        Some(json!(null)),
        Some(json!(0)),
        Some(json!({"answer": false})),
    ] {
        let wire = wire(result);
        let stored = StoredResponse::from_json(map(wire.clone())).unwrap();
        stored.response().unwrap();
        let mut raw = finished("succeeded", false, false);
        raw["data"]["terminalResults"]["c"]["response"] = wire.clone();
        let state = read(&raw);
        state.response("c", noon()).unwrap().unwrap();
        let cold = state.result("c").unwrap().unwrap();
        assert_eq!(Value::Object(cold.into_json()), wire);
    }
}

#[test]
fn test_profiled_nested_core_presence_survives_json_without_promoting_unknown_fields() {
    let leaf =
        json!({"type": "function_result", "call_id": "nested", "result": null, "future": [false]});
    for (kind, edge, nested) in [
        ("future_content", "function_call", leaf.clone()),
        ("future_content", "items", json!([leaf])),
        ("code_interpreter_tool_call", "inputs", json!([leaf])),
        ("code_interpreter_tool_result", "outputs", json!([leaf])),
    ] {
        let profile = json!({"profile": "agent-framework-python.content", "version": 1});
        let wire = json!({"messages": [{"role": "tool", "contents": [{
            "$type": "unknown",
            "content": {"type": kind, "future_outer": [0], edge: nested},
            "pythonContentEncoding": profile,
        }]}]});
        let stored = StoredResponse::from_json(map(wire.clone())).unwrap();
        let answer = stored.response().unwrap();
        assert_eq!(answer.messages[0].contents[0].type_name(), kind);
        // A second way through the state reads the same.
        let again = StoredResponse::new(&answer, None).unwrap();
        assert_eq!(again.response().unwrap(), answer);
        assert_eq!(Value::Object(stored.into_json()), wire);
    }
}

#[test]
fn test_nested_approval_base_fields_never_invoke_subclass_or_raw_serializers() {
    let business = json!({
        "type": "untrusted.Business", "$runtimeType": "untrusted.Type",
        "function_call": {"not": "a content"}, "answer": false,
    });
    let call =
        json!({"type": "function_call", "call_id": "call", "name": "tool", "arguments": business});
    let approvals = [
        json!({"type": "function_approval_request", "id": "a", "function_call": call, "user_input_request": true}),
        json!({"type": "function_approval_response", "id": "a", "function_call": call, "approved": false}),
    ];
    for approval in approvals {
        for content in [
            approval.clone(),
            json!({"type": "function_result", "call_id": "outer", "items": [approval]}),
            json!({"type": "code_interpreter_tool_result", "outputs": [approval]}),
        ] {
            let answer: AgentResponse = serde_json::from_value(
                json!({"messages": [{"role": "assistant", "contents": [content]}]}),
            )
            .unwrap();
            let stored = StoredResponse::new(&answer, None).unwrap();
            assert_eq!(stored.response().unwrap(), answer, "{content}");
        }
    }
}

#[test]
fn test_content_business_json_is_not_a_nested_content_edge() {
    let business = json!({
        "type": "untrusted.Business", "function_call": {"not": "a content"},
        "items": [{"no_type": false}], "$runtimeType": "untrusted.Type",
    });
    for (kind, field, value) in [
        ("function_result", "result", business.clone()),
        ("function_call", "arguments", business.clone()),
        ("mcp_server_tool_result", "output", business.clone()),
        ("image_generation_tool_result", "outputs", json!([business])),
        ("text", "additional_properties", business.clone()),
    ] {
        let mut content = json!({"type": kind, "call_id": "c", "name": "tool", "text": "x"});
        content[field] = value.clone();
        let answer: AgentResponse = serde_json::from_value(
            json!({"messages": [{"role": "assistant", "contents": [content]}]}),
        )
        .unwrap();
        let stored = StoredResponse::new(&answer, None).unwrap();
        let cold = stored.response().unwrap();
        assert_eq!(json!(cold.messages[0].contents[0])[field], value, "{kind}");
    }
}
