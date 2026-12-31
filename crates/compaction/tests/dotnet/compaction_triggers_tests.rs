use agent_framework_compaction::{Groups, Trigger};
use agent_framework_core::transcript::{CharacterEstimate, MessageList};
use agent_framework_core::types::Message;

use crate::talk::{call, tool_text};

fn fires(trigger: &Trigger, messages: Vec<Message>) -> bool {
    let mut list = MessageList::from(messages);
    trigger.fires(&Groups::of(&mut list, Some(&CharacterEstimate)))
}

fn users(texts: &[&str]) -> Vec<Message> {
    texts.iter().map(|text| Message::user(*text)).collect()
}

#[test]
fn tokens_exceed_returns_true_when_above_threshold() {
    assert!(fires(&Trigger::tokens_exceed(0), users(&["Hello world"])));
}

#[test]
fn tokens_exceed_returns_false_when_below_threshold() {
    assert!(!fires(&Trigger::tokens_exceed(999_999), users(&["Hi"])));
}

#[test]
fn messages_exceed_returns_expected_result() {
    let trigger = Trigger::messages_exceed(2);
    assert!(!fires(&trigger, users(&["A", "B"])));
    assert!(fires(&trigger, users(&["A", "B", "C"])));
}

#[test]
fn turns_exceed_returns_expected_result() {
    let trigger = Trigger::turns_exceed(1);
    let mut messages = vec![Message::user("Q1"), Message::assistant("A1")];
    assert!(!fires(&trigger, messages.clone()));
    messages.push(Message::user("Q2"));
    assert!(fires(&trigger, messages));
}

#[test]
fn groups_exceed_returns_expected_result() {
    let messages = vec![
        Message::user("A"),
        Message::assistant("B"),
        Message::user("C"),
    ];
    assert!(fires(&Trigger::groups_exceed(2), messages.clone()));
    assert!(!fires(&Trigger::groups_exceed(3), messages));
}

#[test]
fn has_tool_calls_returns_true_when_tool_call_group_exists() {
    let messages = vec![Message::user("Q1"), call("c1", "fn"), tool_text("result")];
    assert!(fires(&Trigger::has_tool_calls(), messages));
}

#[test]
fn has_tool_calls_returns_false_when_no_tool_call_group() {
    let messages = vec![Message::user("Hello"), Message::assistant("Hi!")];
    assert!(!fires(&Trigger::has_tool_calls(), messages));
}

#[test]
fn all_requires_all_conditions() {
    let trigger = Trigger::all([Trigger::tokens_exceed(0), Trigger::messages_exceed(5)]);
    assert!(!fires(&trigger, users(&["A"])));
    assert!(fires(&trigger, users(&["A", "B", "C", "D", "E", "F"])));
}

#[test]
fn any_requires_at_least_one_condition() {
    let large = || Trigger::tokens_exceed(999_999);
    let trigger = Trigger::any([large(), Trigger::messages_exceed(0)]);
    assert!(fires(&trigger, users(&["A"])));
    let trigger = Trigger::any([large(), Trigger::messages_exceed(1)]);
    assert!(!fires(&trigger, users(&["A"])));
}

#[test]
fn all_empty_triggers_returns_true() {
    assert!(fires(&Trigger::all([]), users(&["A"])));
}

#[test]
fn any_empty_triggers_returns_false() {
    assert!(!fires(&Trigger::any([]), users(&["A"])));
}

#[test]
fn tokens_below_returns_true_when_below_threshold() {
    assert!(fires(&Trigger::tokens_below(999_999), users(&["Hi"])));
}

#[test]
fn tokens_below_returns_false_when_above_threshold() {
    assert!(!fires(&Trigger::tokens_below(0), users(&["Hello world"])));
}

#[test]
fn always_returns_true() {
    assert!(fires(&Trigger::always(), users(&["A"])));
    assert!(fires(&Trigger::always(), Vec::new()));
}
