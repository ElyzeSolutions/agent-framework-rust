use agent_framework_core::types::{Content, FunctionResult, Message, Role, ToolOutput};
use serde_json::{Value, json};

use crate::service::{assistant, conversation};

/// The block of a result.
fn block(result: Content) -> Value {
    let id = result.as_function_result().unwrap().call_id.clone();
    let messages = conversation(vec![
        assistant(vec![Content::function_call(id, "tool", "{}")]),
        Message::new(Role::TOOL, vec![result]),
    ]);
    messages[1]["content"][0].clone()
}

/// The parts of a result with this value.
fn parts(value: impl Into<ToolOutput>) -> Value {
    block(Content::function_result("c", value))["toolResult"]["content"].clone()
}

fn failed(mut result: Content, exception: &str) -> Content {
    let body = result.as_function_result_mut().unwrap();
    body.exception = Some(exception.to_owned());
    result
}

#[test]
fn test_convert_content_to_bedrock_block_handles_errors_and_missing_items() {
    let diagnostic = "test-token-value at /srv/private/tool.py";
    let items = vec![Content::text("summary"), Content::data(b"x", "image/png")];
    let rich = failed(Content::function_result("call-1", items), diagnostic);
    let restored = Content::from_json(rich.to_json()).unwrap();
    let rich = block(restored);
    let expected =
        json!({"toolUseId": "call-1", "content": [{"text": "summary"}], "status": "error"});
    assert_eq!(rich, json!({"toolResult": expected}));
    assert!(!rich.to_string().contains(diagnostic));

    let empty = failed(Content::function_result("call-empty", "failed"), "");
    assert_eq!(block(empty)["toolResult"]["status"], "error");

    let plain = Content::from(FunctionResult {
        call_id: "call-2".into(),
        result: Some(json!({"answer": 42})),
        ..FunctionResult::default()
    });
    let expected =
        json!({"toolUseId": "call-2", "content": [{"json": {"answer": 42}}], "status": "success"});
    assert_eq!(block(plain), json!({"toolResult": expected}));

    let file = Content::data(b"x", "text/plain");
    let messages = conversation(vec![
        Message::user("hi"),
        Message::new(Role::USER, vec![file]),
    ]);
    assert_eq!(
        messages,
        [json!({"role": "user", "content": [{"text": "hi"}]})]
    );
}

/// The service takes only an object as JSON, so a list becomes its parts also inside of a list.
#[test]
fn test_tool_result_helpers_cover_text_json_and_sequence_values() {
    assert_eq!(parts("plain text"), json!([{"text": "plain text"}]));
    let mixed = json!([{"answer": 1}, "done"]);
    let expected = json!([{"json": {"answer": 1}}, {"text": "done"}]);
    assert_eq!(parts(mixed), expected);
    assert_eq!(parts("[]"), json!([{"text": ""}]));
    assert_eq!(
        parts(json!(["a", 2])),
        json!([{"text": "a"}, {"text": "2"}])
    );
    assert_eq!(parts(Content::text("hello")), json!([{"text": "hello"}]));
    assert_eq!(parts(json!({"value": 1})), json!([{"json": {"value": 1}}]));
}
