//! The conversation out of the events of a workflow.

mod reasoning;

use agent_framework_ag_ui::SnapshotBuilder;

use super::*;

/// One event with these fields.
fn new(kind: &str, fields: &Value) -> Value {
    let mut event = json!({"type": kind});
    extend(&mut event, fields);
    event
}

fn text_start(id: &str) -> Value {
    new(
        "TEXT_MESSAGE_START",
        &json!({"messageId": id, "role": "assistant"}),
    )
}

fn text(id: &str, delta: &str) -> Value {
    new(
        "TEXT_MESSAGE_CONTENT",
        &json!({"messageId": id, "delta": delta}),
    )
}

fn text_end(id: &str) -> Value {
    new("TEXT_MESSAGE_END", &json!({"messageId": id}))
}

fn block(id: &str) -> Value {
    new("REASONING_START", &json!({"messageId": id}))
}

fn block_end(id: &str) -> Value {
    new("REASONING_END", &json!({"messageId": id}))
}

fn thought_start(id: &str) -> Value {
    new(
        "REASONING_MESSAGE_START",
        &json!({"messageId": id, "role": "reasoning"}),
    )
}

fn thought(id: &str, delta: &str) -> Value {
    new(
        "REASONING_MESSAGE_CONTENT",
        &json!({"messageId": id, "delta": delta}),
    )
}

fn thought_end(id: &str) -> Value {
    new("REASONING_MESSAGE_END", &json!({"messageId": id}))
}

fn protected(id: &str, value: &str) -> Value {
    let fields = json!({"subtype": "message", "entityId": id, "encryptedValue": value});
    new("REASONING_ENCRYPTED_VALUE", &fields)
}

fn call(id: &str, name: &str) -> Value {
    new(
        "TOOL_CALL_START",
        &json!({"toolCallId": id, "toolCallName": name}),
    )
}

fn call_in(message: &str, id: &str, name: &str) -> Value {
    let fields = json!({"toolCallId": id, "toolCallName": name, "parentMessageId": message});
    new("TOOL_CALL_START", &fields)
}

fn arguments(id: &str, delta: &str) -> Value {
    new("TOOL_CALL_ARGS", &json!({"toolCallId": id, "delta": delta}))
}

fn result(message: &str, id: &str, content: &str) -> Value {
    let fields = json!({"messageId": message, "toolCallId": id, "content": content});
    new("TOOL_CALL_RESULT", &fields)
}

fn see(builder: &mut SnapshotBuilder, events: &[Value]) -> Value {
    for one in events {
        builder.observe(&event(one));
    }
    json!(builder.build().messages)
}

/// The messages after these events.
fn seen(events: &[Value]) -> Value {
    see(&mut SnapshotBuilder::default(), events)
}

/// The role of each message, with its calls, the call that it answers, or its text.
fn shapes(messages: &Value) -> Value {
    let shape = |message: &Value| {
        let calls = message.get("tool_calls").map(|calls| each(calls, "id"));
        let call_id = message.get("toolCallId").cloned();
        let content = calls
            .or(call_id)
            .unwrap_or_else(|| message["content"].clone());
        json!([message["role"], content])
    };
    items(messages).map(shape).collect()
}

#[test]
fn test_workflow_snapshot_builder_splits_tool_call_groups() {
    let messages = seen(&[
        call("call-a", "toolA"),
        arguments("call-a", r#"{"x": 1}"#),
        result("result-a", "call-a", "resA"),
        text_start("text-1"),
        text("text-1", "thinking"),
        text_end("text-1"),
        call("call-b", "toolB"),
        result("result-b", "call-b", "resB"),
    ]);
    assert_eq!(
        shapes(&messages),
        json!([
            ["assistant", ["call-a"]],
            ["tool", "call-a"],
            ["assistant", "thinking"],
            ["assistant", ["call-b"]],
            ["tool", "call-b"],
        ])
    );
}

#[test]
fn test_workflow_snapshot_builder_attaches_encrypted_value_after_block_closed() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "hidden"),
        thought_end("reason-1"),
        protected("reason-1", "late-cipher"),
    ]);
    assert_eq!(
        messages,
        json!([{"id": "reason-1", "role": "reasoning", "content": "hidden", "encryptedValue": "late-cipher"}])
    );
}

#[test]
fn test_workflow_snapshot_builder_attaches_encrypted_value_after_intervening_output() {
    let messages = seen(&[
        thought_start("reason-1"),
        thought("reason-1", "thinking"),
        thought_end("reason-1"),
        text_start("text-1"),
        text("text-1", "answer"),
        protected("reason-1", "cipher"),
    ]);
    assert_eq!(
        messages,
        json!([
            {"id": "reason-1", "role": "reasoning", "content": "thinking", "encryptedValue": "cipher"},
            {"id": "text-1", "role": "assistant", "content": "answer"},
        ])
    );
}

#[test]
fn test_workflow_snapshot_builder_ignores_tool_call_encrypted_values() {
    let mut value = protected("call-a", "cipher");
    value["subtype"] = json!("tool-call");
    assert_eq!(seen(&[value]), json!([]));
}

#[test]
fn test_workflow_snapshot_builder_preserves_safe_bounded_mcp_replay() {
    let host = r#"{"structuredContent":{"widget":"host"}}"#;
    let model = json!([{"type": "text", "text": "Model summary"}]);
    let mut answer = result("result", "mcp-call", host);
    extend(
        &mut answer,
        &json!({"role": "tool", MCP_RESULT: true, HOST_PAYLOAD: host, MODEL_CONTENT: model}),
    );
    let messages = seen(&[answer]);
    assert_eq!(messages[0]["content"], "Model summary");
    assert_eq!(messages[0][HOST_PAYLOAD], host);
    assert_eq!(messages[0][MODEL_CONTENT], model);
}

/// Python looks at the index. Here a text with the id of any message before it must get a new id.
#[test]
fn test_workflow_snapshot_builder_message_id_index_tracks_every_append() {
    let events = [
        call_in("msg-1", "call-1", "toolA"),
        arguments("call-1", "{}"),
        block("reason-1"),
        thought_start("reason-1"),
        thought("reason-1", "why"),
        result("result-1", "call-1", "ok"),
        text_start("text-1"),
        text("text-1", "answer"),
        text_end("text-1"),
    ];
    let known = ["seed-1", "msg-1", "reason-1", "result-1", "text-1"];
    for id in known {
        let seed = json!([{"id": "seed-1", "role": "user", "content": "hi"}]);
        let mut builder = SnapshotBuilder::new(objects(&seed)).expect("a builder");
        see(&mut builder, &events);
        let messages = see(&mut builder, &[text(id, "again"), text_end(id)]);
        assert_eq!(len(&messages), known.len() + 1);
        assert_eq!(set(&each(&messages, "id")).len(), known.len() + 1, "{id}");
    }
}

#[test]
fn test_workflow_snapshot_builder_keeps_both_interleaved_text_messages_without_starts() {
    let messages = seen(&[
        text("from-agent-a", "branch A"),
        text("from-agent-b", "branch B"),
    ]);
    assert_eq!(
        messages,
        json!([
            {"id": "from-agent-a", "role": "assistant", "content": "branch A"},
            {"id": "from-agent-b", "role": "assistant", "content": "branch B"},
        ])
    );
}
