//! Which messages are summaries. A program for .NET marks them with `_is_summary`, and its stored conversations have this mark.

use agent_framework_compaction::Groups;
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::Message;
use serde_json::{Value, json};

use super::{SYSTEM, TEXT, USER};

const IS_SUMMARY: &str = "_is_summary";

fn is_summary(message: Message) -> bool {
    let mut list = MessageList::from(vec![message]);
    let groups = Groups::of(&mut list, None);
    assert_eq!(groups.len(), 1);
    let group = groups.get(0).unwrap();
    assert_eq!(group.kind(), TEXT);
    group.is_summary()
}

fn marked(value: Value) -> Message {
    Message::assistant("Hello").with_property(IS_SUMMARY, value)
}

#[test]
fn create_summary_message_creates_summary_group() {
    let text = "[Summary of earlier conversation]: key facts...";
    assert!(is_summary(
        Message::assistant(text).with_property(IS_SUMMARY, true)
    ));
    // A summary of this crate has another mark.
    let mut list = MessageList::from(vec![Message::user("Q1"), Message::assistant("A1")]);
    let mut groups = Groups::of(&mut list, None);
    groups.summarize(&[0, 1], "summary", "Q1 and A1", "summarized");
    assert!(groups.finish());
    let groups = Groups::of(&mut list, None);
    let summaries: Vec<_> = groups.iter().map(|group| group.is_summary()).collect();
    assert_eq!(summaries, [true, false, false]);
}

#[test]
fn create_summary_among_other_messages_groups_correctly() {
    let mut list = MessageList::from(vec![
        Message::system("You are helpful."),
        marked(json!(true)),
        Message::user("Continue..."),
    ]);
    let groups = Groups::of(&mut list, None);
    let found: Vec<_> = groups
        .iter()
        .map(|group| (group.kind(), group.is_summary()))
        .collect();
    assert_eq!(found, [(SYSTEM, false), (TEXT, true), (USER, false)]);
}

#[test]
fn create_with_assistant_non_summary_with_properties_falls_to_assistant_text() {
    let message = Message::assistant("Regular response").with_property("someOtherKey", "value");
    assert!(!is_summary(message));
}

#[test]
fn create_with_summary_property_false_is_not_summary() {
    assert!(!is_summary(marked(json!(false))));
}

#[test]
fn create_with_summary_property_non_bool_is_not_summary() {
    assert!(!is_summary(marked(json!("true"))));
}

#[test]
fn create_with_summary_property_null_value_is_not_summary() {
    assert!(!is_summary(marked(Value::Null)));
}

#[test]
fn create_with_no_additional_properties_is_not_summary() {
    assert!(!is_summary(Message::assistant("Plain response")));
}

#[test]
fn summary_property_key_is_respected() {
    for (value, expected) in [
        (None, false),
        (Some(json!(false)), false),
        (Some(Value::Null), false),
        (Some(json!("Unexpected string")), false),
        (Some(json!(1)), false),
        (Some(json!(true)), true),
    ] {
        let mut message = Message::assistant("Hello");
        if let Some(value) = value.clone() {
            message = message.with_property(IS_SUMMARY, value);
        }
        // Also after a store.
        let json = serde_json::to_string(&message).unwrap();
        let stored: Message = serde_json::from_str(&json).unwrap();
        assert_eq!(is_summary(message), expected, "{value:?}");
        assert_eq!(is_summary(stored), expected, "{value:?}");
    }
    // Only a text of the model can be a summary.
    let mut list = MessageList::from(vec![Message::user("Hi").with_property(IS_SUMMARY, true)]);
    let groups = Groups::of(&mut list, None);
    assert!(!groups.get(0).unwrap().is_summary());
}
