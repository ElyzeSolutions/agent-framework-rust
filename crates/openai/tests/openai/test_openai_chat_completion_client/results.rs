//! Results of tools, and the roles of the messages with them.

use agent_framework_core::types::{Content, FunctionResult, Message, ToolOutput};
use agent_framework_testkit::Logs;
use serde_json::{Value, json};

use crate::completions::{client, write_one, written};
use crate::requests::assistant;

fn sent(result: FunctionResult) -> Value {
    write_one(Message::tool(vec![result.into()]))
}

fn text(text: &str) -> FunctionResult {
    FunctionResult {
        call_id: "call-123".into(),
        result: Some(text.into()),
        ..FunctionResult::default()
    }
}

#[test]
fn test_function_result_falsy_values_handling() {
    for value in ["[]", "", "false"] {
        assert_eq!(sent(text(value))["content"], value);
        let content = Content::function_result("call-123", value);
        assert_eq!(write_one(Message::tool(vec![content]))["content"], value);
    }
}

#[test]
fn test_function_result_exception_handling() {
    let result = FunctionResult {
        exception: Some("Test error message".into()),
        ..text("Error: Function failed.")
    };
    let sent = sent(result);
    assert_eq!(sent["content"], "Error: Function failed.");
    assert_eq!(sent["tool_call_id"], "call-123");
}

#[test]
fn test_function_result_with_rich_items_warns_and_omits() {
    let logs = Logs::start();
    let items = vec![
        Content::text("Result text"),
        Content::data(b"image_bytes", "image/png"),
    ];
    let sent = sent(FunctionResult::new("call_rich", items));
    let [warning] = <[_; 1]>::try_from(logs.warnings()).unwrap();
    assert!(
        warning.contains("does not support rich content"),
        "{warning}"
    );
    let expected = json!({"role": "tool", "tool_call_id": "call_rich", "content": "Result text"});
    assert_eq!(sent, expected);
}

#[test]
fn test_mixed_approval_resume_roles_serialize_function_result_as_tool() {
    let consent = Content::consent_request("https://example.com/consent");
    let messages = [
        Message::tool(vec![Content::function_result(
            "call_completed",
            "completed",
        )]),
        assistant(vec![consent]),
    ];
    let expected = json!({
        "role": "tool",
        "tool_call_id": "call_completed",
        "content": "completed",
    });
    assert_eq!(written(&client(), &messages), [expected]);
}

#[test]
fn test_parse_result_string_passthrough() {
    let contents = ToolOutput::from("simple string").into_contents();
    let [content] = contents.as_slice() else {
        panic!("{contents:?}")
    };
    assert_eq!(content.as_text(), Some("simple string"));
}
