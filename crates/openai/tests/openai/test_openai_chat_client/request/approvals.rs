//! Questions to a person: whether a call may run.

use agent_framework_agent::remove_finished_approvals;
use agent_framework_core::types::{Content, Message, Role};
use serde_json::json;

use crate::requests::{NOTHING, assistant, continued, map, part, stateless, types, user};

/// A call that the service runs after somebody allowed it, as Python saves it.
fn hosted_call(id: &str) -> Content {
    let call = json!({
        "type": "function_call",
        "call_id": id,
        "name": "sensitive_action",
        "arguments": r#"{"action": "delete"}"#,
        "additional_properties": {"server_label": "hosted_server"},
    });
    Content::from_json(map(call)).unwrap()
}

/// Without a server, the call belongs to this program and the answer says nothing to the service.
#[test]
fn test_prepare_content_for_opentool_approval_response() {
    let answer = Content::approval_response("approval_001", true, Some(hosted_call("call_123")));
    assert_eq!(
        part(Role::ASSISTANT, answer).unwrap(),
        json!({
            "type": "mcp_approval_response",
            "approval_request_id": "approval_001",
            "approve": true,
        })
    );
}

#[test]
fn test_prepare_message_for_openai_with_function_approval_response() {
    let answer = Content::approval_response("approval_003", true, Some(hosted_call("call_789")));
    let input = stateless(&[user(vec![answer])]);
    assert_eq!(
        json!(input),
        json!([{
            "type": "mcp_approval_response",
            "approval_request_id": "approval_003",
            "approve": true,
        }])
    );
}

#[test]
fn test_function_approval_response_with_mcp_tool_call() {
    let arguments = r#"{"action": "delete"}"#;
    let call = Content::mcp_call(
        "mcp_call_999",
        "SecureServer",
        "sensitive_action",
        arguments,
    );
    let call = call.with_property("server_label", "SecureServer");
    let answer = Content::approval_response("approval_mcp_001", false, Some(call));
    let sent = part(Role::ASSISTANT, answer).unwrap();
    assert_eq!(sent["type"], "mcp_approval_response");
    assert_eq!(sent["approval_request_id"], "approval_mcp_001");
    assert_eq!(sent["approve"], false);
}

#[test]
fn test_prepare_messages_strips_approval_request_but_keeps_response_under_storage() {
    for approved in [true, false] {
        let request = Content::approval_request("approval_req_1", hosted_call("mcp_1"));
        let answer = request.to_approval_response(approved).unwrap();
        let messages = [assistant(vec![request]), user(vec![answer])];
        let input = continued(&messages);
        assert_eq!(types(&input), ["mcp_approval_response"]);
        assert_eq!(input[0]["approval_request_id"], "approval_req_1");
        assert_eq!(input[0]["approve"], approved);
        let input = stateless(&messages);
        assert_eq!(
            types(&input),
            ["mcp_approval_request", "mcp_approval_response"]
        );
    }
}

#[test]
fn test_prepare_messages_drops_local_approval_controls() {
    let call = Content::function_call("local_1", "ask_user", "{}");
    let request = Content::approval_request("local_approval_1", call);
    let answer = request.to_approval_response(true).unwrap();
    let messages: [Message; 2] = [assistant(vec![request]), user(vec![answer])];
    assert_eq!(stateless(&messages), NOTHING);
    assert_eq!(continued(&messages), NOTHING);
}

/// A history gives the question to the service as long as nobody answered it.
#[test]
fn test_stateless_history_preserves_pending_hosted_approval_request_until_response() {
    let request = Content::approval_request("approval_pending", hosted_call("mcp_pending"));
    let response = request.to_approval_response(true).unwrap();
    let pending = vec![assistant(vec![request])];
    let mut resolved = pending.clone();
    resolved.push(user(vec![response]));
    let input = stateless(&remove_finished_approvals(pending));
    assert_eq!(types(&input), ["mcp_approval_request"]);
    assert_eq!(stateless(&remove_finished_approvals(resolved)), NOTHING);
}
