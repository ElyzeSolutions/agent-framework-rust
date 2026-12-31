//! Marks for the prompt cache of the service.

use agent_framework_core::types::{Content, Message, Role};
use serde_json::{Value, json};

use crate::completions::{part, write_one};

fn marked(text: &str, mark: Value) -> Content {
    Content::text(text).with_property("prompt_cache_breakpoint", mark)
}

/// The message keeps its list, and the part has the mark.
fn check_kept(role: Role) {
    let text = marked("stable prefix", json!({"mode": "explicit"}));
    let sent = write_one(Message::new(role, vec![text]));
    let expected = json!([{
        "type": "text",
        "text": "stable prefix",
        "prompt_cache_breakpoint": {"mode": "explicit"},
    }]);
    assert_eq!(sent["content"], expected);
}

/// Something that is not a mark changes nothing.
fn check_left_out(role: Role) {
    let sent = write_one(Message::new(
        role,
        vec![marked("prefix", json!("explicit"))],
    ));
    assert_eq!(sent["content"], "prefix");
}

#[test]
fn test_prepare_message_text_prompt_cache_breakpoint_keeps_parts() {
    check_kept(Role::USER);
}

#[test]
fn test_prepare_message_text_without_breakpoint_flattens_to_string() {
    assert_eq!(write_one(Message::user("hello"))["content"], "hello");
}

#[test]
fn test_prepare_message_system_prompt_cache_breakpoint_keeps_parts() {
    check_kept(Role::SYSTEM);
}

#[test]
fn test_prepare_message_system_without_breakpoint_keeps_string_form() {
    let sent = write_one(Message::system("plain system"));
    assert_eq!(sent["content"], "plain system");
}

#[test]
fn test_prepare_message_system_non_mapping_breakpoint_stays_string_form() {
    check_left_out(Role::SYSTEM);
}

#[test]
fn test_prepare_message_developer_prompt_cache_breakpoint_keeps_parts() {
    check_kept(Role::DEVELOPER);
}

#[test]
fn test_prepare_message_developer_non_mapping_breakpoint_stays_string_form() {
    check_left_out(Role::DEVELOPER);
}

#[test]
fn test_prepare_message_user_non_mapping_breakpoint_stays_string_form() {
    check_left_out(Role::USER);
}

#[test]
fn test_prepare_content_for_openai_image_prompt_cache_breakpoint() {
    let mark = json!({"mode": "explicit"});
    let image = Content::uri("https://example.com/x.png", Some("image/png"));
    let image = image.unwrap();
    let part = part(image.with_property("prompt_cache_breakpoint", mark.clone())).unwrap();
    assert_eq!(part["type"], "image_url");
    assert_eq!(part["prompt_cache_breakpoint"], mark);
}
