//! The name of the author of a message.

use agent_framework_core::types::{Content, Message, Role};
use serde_json::json;

use crate::completions::write_one;

#[test]
fn test_prepare_message_sanitizes_author_name() {
    let hello = |name: &str| write_one(Message::assistant("hello").with_author(name));
    assert_eq!(
        hello("My Agent"),
        json!({"role": "assistant", "name": "MyAgent", "content": "hello"})
    );
    let system = Message::system("be helpful").with_author("orchestrator/planner");
    assert_eq!(
        write_one(system),
        json!({"role": "system", "content": "be helpful", "name": "orchestratorplanner"})
    );
    assert_eq!(
        hello("<|/\\>"),
        json!({"role": "assistant", "content": "hello"})
    );
    assert_eq!(hello(&"a".repeat(100))["name"], "a".repeat(64));
}

#[test]
fn test_prepare_message_keeps_valid_author_name() {
    assert_eq!(
        write_one(Message::assistant("hello").with_author("Agent_42")),
        json!({"role": "assistant", "name": "Agent_42", "content": "hello"})
    );
}

#[test]
fn test_prepare_message_with_author_name() {
    let sent = write_one(Message::user("Hello").with_author("TestUser"));
    assert_eq!(sent["name"], "TestUser");
}

#[test]
fn test_prepare_message_with_tool_result_author_name() {
    let result = Content::function_result("call_123", "result");
    let message = Message::new(Role::TOOL, vec![result]);
    let sent = write_one(message.with_author("ShouldNotAppear"));
    assert!(sent.get("name").is_none(), "{sent}");
}
