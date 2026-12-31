//! Reasoning of earlier answers.

use agent_framework_core::types::{Content, Message, Role};
use serde_json::json;

use crate::requests::{NOTHING, assistant, continued, part, stateless, types, user};

/// Reasoning that can go back to the service.
pub(super) fn encrypted(id: &str, text: &str) -> Content {
    let mut content = plain(id, text);
    content.as_reasoning_mut().unwrap().protected_data = Some("encrypted-reasoning".into());
    content
}

/// Reasoning without its encrypted form.
pub(super) fn plain(id: &str, text: &str) -> Content {
    let mut content = Content::reasoning(text);
    content.as_reasoning_mut().unwrap().id = Some(id.into());
    content
}

pub(super) fn call(id: &str, name: &str) -> Content {
    Content::function_call(id, name, "{}")
}

#[test]
fn test_prepare_messages_for_openai_keeps_active_function_call_for_tool_loop() {
    let thought = encrypted("rs_abc123", "Let me analyze the request");
    let search = Content::function_call("call_123", "search_hotels", r#"{"city": "Paris"}"#);
    let thought = thought.with_property("status", "completed");
    let messages = [assistant(vec![thought, search])];
    assert_eq!(continued(&messages), NOTHING);
    assert_eq!(types(&stateless(&messages)), ["reasoning", "function_call"]);
}

#[test]
fn test_prepare_messages_for_openai_replays_middleware_terminated_function_group() {
    let thought = encrypted("rs_terminated", "I need to call the guarded tool");
    let thought = thought.with_property("status", "completed");
    let input = stateless(&[
        assistant(vec![thought, call("call_terminated", "guarded_tool")]),
        Message::tool(vec![Content::function_result(
            "call_terminated",
            "Blocked by policy",
        )]),
    ]);
    assert_eq!(
        types(&input),
        ["reasoning", "function_call", "function_call_output"]
    );
    assert_eq!(input[0]["encrypted_content"], "encrypted-reasoning");
    assert_eq!(input[2]["output"], "Blocked by policy");
}

#[test]
fn test_prepare_messages_for_openai_replays_active_parallel_function_group() {
    let input = stateless(&[
        assistant(vec![
            encrypted("rs_parallel", "I need both tools."),
            call("call_done", "first_tool"),
            call("call_pending", "second_tool"),
        ]),
        Message::tool(vec![Content::function_result("call_done", "first result")]),
    ]);
    let expected = [
        "reasoning",
        "function_call",
        "function_call",
        "function_call_output",
    ];
    assert_eq!(types(&input), expected);
    assert_eq!(input[1]["call_id"], "call_done");
    assert_eq!(input[2]["call_id"], "call_pending");
    assert_eq!(
        input[3],
        json!({"type": "function_call_output", "call_id": "call_done", "output": "first result"})
    );
}

#[test]
fn test_prepare_messages_for_openai_full_conversation_with_reasoning() {
    let thought = encrypted("rs_test123", "I need to search for hotels");
    let search = Content::function_call("call_1", "search_hotels", r#"{"city": "Paris"}"#);
    let input = stateless(&[
        user(vec![Content::text("search for hotels")]),
        assistant(vec![
            thought.with_property("status", "completed"),
            search.with_property("fc_id", "fc_test456"),
        ]),
        Message::tool(vec![Content::function_result(
            "call_1",
            "Found 3 hotels in Paris",
        )]),
        Message::assistant("I found hotels for you"),
    ]);
    assert_eq!(
        types(&input),
        [
            "message",
            "reasoning",
            "function_call",
            "function_call_output",
            "message"
        ]
    );
    assert_eq!(
        input[1],
        json!({
            "type": "reasoning",
            "id": "rs_test123",
            "summary": [{"type": "summary_text", "text": "I need to search for hotels"}],
            "encrypted_content": "encrypted-reasoning",
            "status": "completed",
        })
    );
}

#[test]
fn test_prepare_content_for_openai_text_reasoning_comprehensive() {
    let thought = plain("rs_comprehensive", "Comprehensive reasoning summary")
        .with_property("status", "in_progress")
        .with_property("reasoning_text", "Step-by-step analysis")
        .with_property("encrypted_content", "secure_data_456");
    assert_eq!(
        part(Role::ASSISTANT, thought).unwrap(),
        json!({
            "type": "reasoning",
            "id": "rs_comprehensive",
            "summary": [{"type": "summary_text", "text": "Comprehensive reasoning summary"}],
            "status": "in_progress",
            "content": [{"type": "reasoning_text", "text": "Step-by-step analysis"}],
            "encrypted_content": "secure_data_456",
        })
    );
}
