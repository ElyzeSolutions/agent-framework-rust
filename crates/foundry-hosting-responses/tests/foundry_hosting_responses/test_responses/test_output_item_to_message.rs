//! Items that the store has.

use agent_framework_foundry_hosting_responses::testkit::messages_of_history;
use serde_json::{Value, json};

use super::items;
use crate::support::convert::{From, assert_read, read, refusal};
use crate::support::map;

const STORE: From = From::Store;

#[test]
fn test_function_call() {
    items::function_call(STORE);
}

#[test]
fn test_function_call_output() {
    items::function_call_output(STORE);
}

#[test]
fn test_function_call_output_without_call_id_raises() {
    items::function_call_output_without_call_id(STORE);
}

#[test]
fn test_reasoning_no_summary() {
    items::reasoning_no_summary(STORE);
}

#[test]
fn test_code_interpreter_call() {
    items::code_interpreter_call(STORE);
}

#[test]
fn test_image_generation_call() {
    items::image_generation_call(STORE);
}

#[test]
fn test_shell_call() {
    items::shell_call(STORE);
}

#[test]
fn test_shell_call_output() {
    items::shell_call_output(STORE);
}

#[test]
fn test_shell_call_output_preserves_timeout() {
    items::shell_call_output_with_timeout(STORE);
}

#[test]
fn test_local_shell_call() {
    items::local_shell_call(STORE);
}

#[test]
fn test_local_shell_call_output() {
    items::local_shell_call_output(STORE);
}

#[test]
fn test_web_search_call() {
    items::web_search_call(STORE);
}

#[test]
fn test_computer_call() {
    items::computer_call(STORE);
}

#[test]
fn test_computer_call_output() {
    items::computer_call_output(STORE);
}

#[test]
fn test_custom_tool_call() {
    items::custom_tool_call(STORE);
}

#[test]
fn test_custom_tool_call_output() {
    items::custom_tool_call_output(STORE);
}

#[test]
fn test_custom_tool_call_output_with_mcp_call_id_routes_to_mcp_server_tool_result() {
    items::custom_tool_call_output_of_mcp(STORE);
}

#[test]
fn test_apply_patch_call() {
    items::apply_patch_call(STORE);
}

#[test]
fn test_apply_patch_call_output() {
    items::apply_patch_call_output(STORE);
}

#[test]
fn test_output_message() {
    items::output_message(STORE);
}

#[test]
fn test_mcp_call() {
    items::mcp_call(STORE, None);
}

#[test]
fn test_mcp_call_with_output_reconstructs_mcp_result_content() {
    items::mcp_call(STORE, Some("found 10 cats"));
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
fn test_message() {
    items::message_with_parts(STORE, &["hi"]);
}

#[test]
fn test_function_call_output_structured_result_is_json() {
    items::function_call_output_as_json(STORE, &json!({"count": 0, "ok": false}));
}

#[test]
fn test_reasoning() {
    items::reasoning(STORE);
}

#[test]
fn test_file_search_call() {
    let result =
        json!([{"file_id": "file_1", "filename": "notes.txt", "score": 0.9, "text": "Result"}]);
    items::file_search_call(STORE, Some(&result));
}

#[test]
fn test_unsupported_type_raises() {
    items::unsupported_type(STORE, "Unsupported OutputItem type: some_unknown_type");
}

#[test]
fn test_computer_call_output_requires_screenshot() {
    for (output, text) in [
        (
            json!({"type": "text"}),
            "must contain a computer screenshot",
        ),
        (
            json!({"type": "computer_screenshot"}),
            "missing its image URL or file ID",
        ),
    ] {
        let item = json!({"type": "computer_call_output", "call_id": "call_cc", "output": output});
        let refusal = refusal(STORE, &item);
        assert!(refusal.contains(text), "{refusal}");
    }
}

#[test]
fn test_computer_history_preserves_ordered_actions_ids_and_safety_checks() {
    let actions =
        json!([{"type": "click", "x": 1, "y": 2}, {"type": "keypress", "keys": ["ENTER"]}]);
    let checks = json!([{"id": "check-1", "code": "untrusted"}]);
    let items = [
        json!({
            "type": "computer_call", "id": "cc-history", "call_id": "call-history", "actions": actions,
            "pending_safety_checks": checks, "status": "completed",
        }),
        json!({
            "type": "computer_call_output", "id": "cco-history", "call_id": "call-history", "status": "completed",
            "output": {"type": "computer_screenshot", "file_id": "file-screenshot"},
            "acknowledged_safety_checks": [{"id": "check-1"}],
        }),
    ];
    let messages = messages_of_history(&items.clone().map(map)).unwrap();
    assert_eq!(messages.len(), 2);
    let call = json!([{
        "type": "computer_tool_call", "id": "cc-history", "call_id": "call-history", "actions": actions,
        "pending_safety_checks": checks,
    }]);
    assert_read(STORE, &items[0], "assistant", &call);
    let result = json!([{
        "type": "computer_tool_result", "id": "cco-history", "call_id": "call-history",
        "screenshot": {"type": "hosted_file", "file_id": "file-screenshot"},
        "acknowledged_safety_checks": [{"id": "check-1"}],
    }]);
    assert_read(STORE, &items[1], "tool", &result);
}

#[test]
fn test_oauth_consent_request() {
    let link = "https://example.com/consent";
    let item = json!({
        "type": "oauth_consent_request", "id": "oauth-1", "consent_link": link, "server_label": "my_server",
    });
    let expected = json!([{
        "type": "oauth_consent_request", "consent_link": link,
        "additional_properties": {"openai": {"server_label": "my_server"}, "server_label": "my_server"},
    }]);
    assert_read(STORE, &item, "assistant", &expected);
}

#[test]
fn test_structured_outputs_dict() {
    let item = json!({"type": "structured_outputs", "id": "so-1", "output": {"answer": 42}});
    let message = read(STORE, &item);
    assert_eq!(message["role"], "assistant");
    let text = message["contents"][0]["text"].as_str().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(text).unwrap(),
        json!({"answer": 42})
    );
}

#[test]
fn test_structured_outputs_string() {
    let item = json!({"type": "structured_outputs", "id": "so-2", "output": "plain text"});
    let expected = json!([{"type": "text", "text": "plain text"}]);
    assert_read(STORE, &item, "assistant", &expected);
}
