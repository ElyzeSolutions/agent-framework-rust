use agent_framework_core::types::Message;
use agent_framework_hosting_openai::chat_completions::messages_from_chat_completions;
use serde_json::{Value, json};

fn read(messages: &Value) -> Vec<Message> {
    messages_from_chat_completions(messages).unwrap()
}

fn role_of(message: Value) -> String {
    read(&json!([message]))[0].role.as_str().to_owned()
}

#[test]
fn to_chat_message_preserves_role_for_text_content() {
    for message in [
        json!({"role": "system", "content": "You are a helpful assistant."}),
        json!({"role": "developer", "content": "Follow these rules."}),
        json!({"role": "user", "content": "Hello!"}),
        json!({"role": "assistant", "content": "Hi there!"}),
        json!({"role": "tool", "content": "result", "tool_call_id": "call_123"}),
    ] {
        assert_eq!(role_of(message.clone()), message["role"]);
    }
}

#[test]
fn to_chat_message_function_message_preserves_role() {
    let message = json!({"role": "function", "name": "get_weather", "content": "sunny"});
    assert_eq!(role_of(message), "function");
}

#[test]
fn to_chat_message_preserves_role_for_multi_part_content() {
    for role in ["system", "developer", "user", "assistant"] {
        let message = json!({"role": role, "content": [{"type": "text", "text": "Hello!"}]});
        assert_eq!(role_of(message), role);
    }
}

#[test]
fn to_chat_message_multi_turn_conversation_preserves_all_roles() {
    let messages = read(&json!([
        {"role": "system", "content": "You are a helpful assistant."},
        {"role": "user", "content": "Hello!"},
        {"role": "assistant", "content": "Hi there! How can I help?"},
        {"role": "user", "content": "What did I just say?"},
    ]));
    let roles: Vec<_> = messages
        .iter()
        .map(|message| message.role.as_str())
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "user"]);
}

#[test]
fn to_chat_message_preserves_text_content() {
    let messages = read(&json!([{"role": "system", "content": "You are a helpful assistant."}]));
    assert_eq!(messages[0].text(), "You are a helpful assistant.");
}
