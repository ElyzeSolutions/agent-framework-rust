//! Items that a caller sends.

use serde_json::json;

use super::items;
use crate::support::convert::{From, assert_read, questions_of_calls, read};

const CALLER: From = From::Caller;

#[test]
fn test_function_call() {
    items::function_call(CALLER);
}

#[test]
fn test_function_call_output() {
    items::function_call_output(CALLER);
}

#[test]
fn test_function_call_output_without_call_id_raises() {
    items::function_call_output_without_call_id(CALLER);
}

#[test]
fn test_reasoning_no_summary() {
    items::reasoning_no_summary(CALLER);
}

#[test]
fn test_code_interpreter_call() {
    items::code_interpreter_call(CALLER);
}

#[test]
fn test_image_generation_call() {
    items::image_generation_call(CALLER);
}

#[test]
fn test_shell_call() {
    items::shell_call(CALLER);
}

#[test]
fn test_shell_call_output() {
    items::shell_call_output(CALLER);
}

#[test]
fn test_shell_call_output_preserves_timeout() {
    items::shell_call_output_with_timeout(CALLER);
}

#[test]
fn test_local_shell_call() {
    items::local_shell_call(CALLER);
}

#[test]
fn test_local_shell_call_output() {
    items::local_shell_call_output(CALLER);
}

#[test]
fn test_web_search_call() {
    items::web_search_call(CALLER);
}

#[test]
fn test_computer_call() {
    items::computer_call(CALLER);
}

#[test]
fn test_computer_call_output() {
    items::computer_call_output(CALLER);
}

#[test]
fn test_custom_tool_call() {
    items::custom_tool_call(CALLER);
}

#[test]
fn test_custom_tool_call_output() {
    items::custom_tool_call_output(CALLER);
}

#[test]
fn test_custom_tool_call_output_with_mcp_call_id_routes_to_mcp_server_tool_result() {
    items::custom_tool_call_output_of_mcp(CALLER);
}

#[test]
fn test_apply_patch_call() {
    items::apply_patch_call(CALLER);
}

#[test]
fn test_apply_patch_call_output() {
    items::apply_patch_call_output(CALLER);
}

#[test]
fn test_output_message() {
    items::output_message(CALLER);
}

#[test]
fn test_mcp_call() {
    items::mcp_call(CALLER, None);
}

#[test]
fn test_mcp_call_with_output_reconstructs_mcp_result_content() {
    items::mcp_call(CALLER, Some("found 10 cats"));
}

#[test]
fn test_mcp_approval_request() {
    items::approval_request();
}

#[test]
fn test_mcp_approval_response() {
    items::approval_response();
}

#[test]
fn test_message_with_input_text_content() {
    items::message_with_parts(CALLER, &["hi there"]);
}

#[test]
fn test_message_with_multiple_contents() {
    items::message_with_parts(CALLER, &["first", "second"]);
}

#[test]
fn test_reasoning_with_summary() {
    items::reasoning(CALLER);
}

#[test]
fn test_file_search_call() {
    items::file_search_call(CALLER, None);
}

#[test]
fn test_unsupported_type_raises() {
    items::unsupported_type(CALLER, "Unsupported Item type: some_unknown_type");
}

#[test]
fn test_message_with_string_content() {
    let item = json!({"type": "message", "role": "user", "content": "hello"});
    assert_read(
        CALLER,
        &item,
        "user",
        &json!([{"type": "text", "text": "hello"}]),
    );
}

#[test]
fn test_function_call_output_non_string() {
    for output in [json!(0), json!(false), json!({"count": 0, "ok": false})] {
        items::function_call_output_as_json(CALLER, &output);
    }
}

#[test]
fn test_mcp_call_maps_issued_approval_request_id_to_native() {
    let call = |id: &str, question: &str| {
        json!({
            "type": "mcp_call", "id": id, "server_label": "my_server", "name": "search", "arguments": "{}",
            "approval_request_id": question,
        })
    };
    let items = [
        call("mcp-known", "mcpr_issued"),
        call("mcp-unknown", "mcpr_forged"),
    ];
    let questions = questions_of_calls(&items, &[("mcpr_issued", "native-a")]);
    assert_eq!(questions, [json!("native-a"), json!(null)]);
}

#[test]
fn test_computer_call_with_ordered_actions_and_safety_checks() {
    let actions = json!([{"type": "move", "x": 1, "y": 2}, {"type": "click", "x": 1, "y": 2}]);
    let checks = json!([{"id": "check-1", "code": "untrusted", "message": "Review this page."}]);
    let item = json!({
        "type": "computer_call", "id": "cc-plural", "call_id": "call-plural", "actions": actions,
        "pending_safety_checks": checks, "status": "completed",
    });
    let expected = json!([{
        "type": "computer_tool_call", "actions": actions, "pending_safety_checks": checks,
    }]);
    assert_read(CALLER, &item, "assistant", &expected);
    let message = read(CALLER, &item);
    let properties = &message["contents"][0]["additional_properties"];
    assert_eq!(properties["computer_action_format"], json!(null));
}

#[test]
fn test_computer_call_output_with_acknowledged_safety_checks() {
    let item = json!({
        "type": "computer_call_output", "id": "cco-plural", "call_id": "call-plural", "status": "completed",
        "output": {"type": "computer_screenshot", "file_id": "file-screenshot"},
        "acknowledged_safety_checks": [{"id": "check-1"}],
    });
    let expected = json!([{
        "type": "computer_tool_result", "id": "cco-plural", "screenshot": {"file_id": "file-screenshot"},
        "acknowledged_safety_checks": [{"id": "check-1"}],
    }]);
    assert_read(CALLER, &item, "tool", &expected);
}

#[test]
fn test_custom_tool_call_output_non_string() {
    let item = json!({"type": "custom_tool_call_output", "call_id": "call_ct2", "output": 123});
    assert_read(CALLER, &item, "tool", &json!([{"result": "123"}]));
}
