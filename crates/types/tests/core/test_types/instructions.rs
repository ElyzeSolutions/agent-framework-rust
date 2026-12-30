//! Instructions before the messages.

use agent_framework_types::{Message, Role, prepend_instructions};

fn texts(messages: &[Message]) -> Vec<String> {
    messages.iter().map(Message::text).collect()
}

#[test]
fn test_prepend_instructions_basic() {
    let messages = vec![Message::user("Hello")];
    let result = prepend_instructions(messages, ["You are helpful."], &Role::SYSTEM);
    assert_eq!(
        result,
        [Message::system("You are helpful."), Message::user("Hello")]
    );
}

#[test]
fn test_prepend_instructions_none() {
    let messages = vec![Message::user("Hello")];
    let result = prepend_instructions(messages.clone(), None::<&str>, &Role::SYSTEM);
    assert_eq!(result, messages);
}

#[test]
fn test_prepend_instructions_skips_duplicate() {
    let messages = vec![Message::system("You are helpful."), Message::user("Hello")];
    let result = prepend_instructions(messages.clone(), ["You are helpful."], &Role::SYSTEM);
    assert_eq!(result, messages);
}

#[test]
fn test_prepend_instructions_skips_duplicate_list() {
    let instructions = ["First instruction", "Second instruction"];
    let mut messages: Vec<_> = instructions.map(Message::system).into();
    messages.push(Message::user("Hello"));
    let result = prepend_instructions(messages.clone(), instructions, &Role::SYSTEM);
    assert_eq!(result, messages);
}

#[test]
fn test_prepend_instructions_adds_when_different() {
    let messages = vec![Message::system("Old instruction"), Message::user("Hello")];
    let result = prepend_instructions(messages, ["New instruction"], &Role::SYSTEM);
    assert_eq!(result[0].role, Role::SYSTEM);
    assert_eq!(
        texts(&result),
        ["New instruction", "Old instruction", "Hello"]
    );
}

#[test]
fn test_prepend_instructions_custom_role() {
    let messages = vec![Message::user("Hello")];
    let result = prepend_instructions(messages, ["Be concise."], &Role::DEVELOPER);
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].role, "developer");
}

#[test]
fn test_prepend_instructions_partial_dedup_preserves_order() {
    let messages = vec![
        Message::system("First instruction").with_id("1"),
        Message::user("Hello"),
    ];
    let instructions = ["First instruction", "Second instruction"];
    let result = prepend_instructions(messages.clone(), instructions, &Role::SYSTEM);
    assert_eq!(
        texts(&result),
        ["First instruction", "Second instruction", "Hello"]
    );
    assert_eq!(result[0], messages[0]);
    assert_eq!(result[2], messages[1]);
}

#[test]
fn test_prepend_instructions_partial_dedup_no_match_keeps_prefix_behavior() {
    let messages = vec![
        Message::system("Different instruction"),
        Message::user("Hello"),
    ];
    let instructions = ["First instruction", "Second instruction"];
    let result = prepend_instructions(messages, instructions, &Role::SYSTEM);
    assert_eq!(
        texts(&result),
        [
            "First instruction",
            "Second instruction",
            "Different instruction",
            "Hello"
        ]
    );
}
