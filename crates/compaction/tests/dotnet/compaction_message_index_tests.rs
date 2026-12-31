mod bytes;
mod summaries;
mod turns;

use agent_framework_compaction::{Groups, annotate, extend, visible_tokens};
use agent_framework_core::transcript::{GroupKind, MessageList};
use agent_framework_core::types::{Content, Message, Role};

use crate::talk::{Words, call, hidden, hide, model, reasons, result, thought, tool_text};

const SYSTEM: GroupKind = GroupKind::System;
const USER: GroupKind = GroupKind::User;
const TEXT: GroupKind = GroupKind::AssistantText;
const CALL: GroupKind = GroupKind::ToolCall;

/// The kind and the number of messages of each group.
fn groups(list: &mut MessageList) -> Vec<(GroupKind, usize)> {
    let groups = Groups::of(list, None);
    groups
        .iter()
        .map(|group| (group.kind(), group.entries().count()))
        .collect()
}

fn groups_of(messages: Vec<Message>) -> Vec<(GroupKind, usize)> {
    groups(&mut MessageList::from(messages))
}

fn tokens(message: Message) -> u64 {
    let mut list = MessageList::from(vec![message]);
    annotate(&mut list, Some(&Words));
    visible_tokens(&list)
}

#[test]
fn create_empty_list_returns_empty_groups() {
    assert_eq!(groups_of(Vec::new()), []);
}

#[test]
fn create_system_message_creates_system_group() {
    let mut list = MessageList::from(vec![Message::system("You are helpful.")]);
    assert_eq!(groups(&mut list), [(SYSTEM, 1)]);
    let mark = list.entries()[0].marks.group.as_ref().unwrap();
    assert_eq!(serde_json::to_value(mark).unwrap()["kind"], "system");
}

#[test]
fn create_user_message_creates_user_group() {
    let mut list = MessageList::from(vec![Message::user("Hello")]);
    assert_eq!(groups(&mut list), [(USER, 1)]);
    let mark = list.entries()[0].marks.group.as_ref().unwrap();
    assert_eq!(serde_json::to_value(mark).unwrap()["kind"], "user");
}

#[test]
fn create_assistant_text_message_creates_assistant_text_group() {
    let mut list = MessageList::from(vec![Message::assistant("Hi there!")]);
    assert_eq!(groups(&mut list), [(TEXT, 1)]);
    let mark = list.entries()[0].marks.group.as_ref().unwrap();
    assert_eq!(
        serde_json::to_value(mark).unwrap()["kind"],
        "assistant_text"
    );
}

#[test]
fn create_mixed_conversation_groups_correctly() {
    let mut list = MessageList::from(vec![
        Message::system("You are helpful."),
        Message::user("What's the weather?"),
        call("call1", "get_weather"),
        tool_text("Sunny"),
        Message::assistant("The weather is sunny!"),
    ]);
    let expected = [(SYSTEM, 1), (USER, 1), (CALL, 2), (TEXT, 1)];
    assert_eq!(groups(&mut list), expected);
    let mark = list.entries()[3].marks.group.as_ref().unwrap();
    assert_eq!(serde_json::to_value(mark).unwrap()["kind"], "tool_call");
}

#[test]
fn create_tool_call_with_text_creates_atomic_group() {
    let answer = Message::tool(vec![
        Content::text("Sunny, 72°F"),
        Content::function_result("call1", "Sunny, 72°F"),
    ]);
    let messages = vec![call("call1", "get_weather"), answer];
    let mut list = MessageList::from(messages.clone());
    assert_eq!(groups(&mut list), [(CALL, 2)]);
    for (entry, message) in list.entries().iter().zip(&messages) {
        assert_eq!(entry.message.contents, message.contents);
    }
}

#[test]
fn create_multiple_tool_results_groups_all_with_assistant() {
    let calls = Message::new(
        Role::ASSISTANT,
        vec![
            Content::function_call("call1", "get_weather", "{}"),
            Content::function_call("call2", "get_time", "{}"),
        ],
    );
    let messages = vec![calls, tool_text("Sunny"), tool_text("3:00 PM")];
    assert_eq!(groups_of(messages), [(CALL, 3)]);
}

#[test]
fn update_no_op_when_no_new_messages() {
    let mut list = MessageList::from(vec![Message::user("Q1"), call("c", "f"), result("c", "r")]);
    annotate(&mut list, None);
    list.take_changes();
    let before = list.clone();
    annotate(&mut list, None);
    extend(&mut list, Vec::<Message>::new(), None);
    assert_eq!(list.len(), 3);
    for (entry, old) in list.entries().iter().zip(before.entries()) {
        assert_eq!((&entry.message, &entry.marks), (&old.message, &old.marks));
    }
    assert_eq!(list.take_changes().len(), 0);
}

#[test]
fn update_preserves_existing_group_exclusion_state() {
    let mut list = MessageList::from(vec![Message::user("Q1"), Message::assistant("A1")]);
    annotate(&mut list, None);
    hide(&mut list, 0);
    extend(&mut list, [Message::user("Q2")], None);
    assert_eq!(hidden(&list), [0]);
    assert_eq!(reasons(&list)[0], Some("Test exclusion"));
    assert_eq!(groups(&mut list), [(USER, 1), (TEXT, 1), (USER, 1)]);
}

#[test]
fn insert_group_with_tokenizer_uses_tokenizer() {
    let mut list = MessageList::from(vec![Message::user("Hello")]);
    annotate(&mut list, Some(&Words));
    let before = visible_tokens(&list);
    let mut groups = Groups::of(&mut list, Some(&Words));
    groups.summarize(&[0], "summary", "Hello world test message", "summarized");
    assert!(groups.finish());
    assert_eq!(hidden(&list), [1]);
    // The JSON text of the message has 14 words in Python. The first message does not count any more.
    assert_eq!(visible_tokens(&list), 14);
    assert_ne!(before, 14);
}

#[test]
fn compute_token_count_handles_text_and_non_text_content() {
    assert_eq!(tokens(Message::user("Hello world")), 12);
    let mut call = Content::function_call("c1", "fn", "{}");
    call.as_function_call_mut().unwrap().arguments = None;
    assert_eq!(tokens(model(call)), 15);
}

#[test]
fn compute_token_count_mixed_text_and_non_text_content() {
    let picture = Content::data([0; 40], "image/png");
    let message = Message::new(Role::USER, vec![Content::text("Hello world"), picture]);
    assert_eq!(tokens(message), 20);
}

#[test]
fn create_reasoning_before_tool_call_groups_atomic() {
    let messages = vec![
        thought("I should look up the weather"),
        call("c1", "get_weather"),
        result("c1", "Sunny"),
    ];
    assert_eq!(groups_of(messages), [(CALL, 3)]);
}

#[test]
fn create_multiple_reasoning_before_tool_call_groups_atomic() {
    let messages = vec![
        thought("First thought"),
        thought("Second thought"),
        call("c1", "search"),
        result("c1", "results"),
    ];
    assert_eq!(groups_of(messages), [(CALL, 4)]);
}

#[test]
fn create_reasoning_between_tool_calls_groups_correctly() {
    let messages = vec![
        thought("Plan: call get_weather"),
        call("c1", "get_weather"),
        result("c1", "Sunny"),
        Message::user("What else?"),
        thought("Plan: call get_time"),
        call("c2", "get_time"),
        result("c2", "3 PM"),
    ];
    assert_eq!(groups_of(messages), [(CALL, 3), (USER, 1), (CALL, 3)]);
}

#[test]
fn create_reasoning_not_followed_by_tool_call_is_assistant_text() {
    let messages = vec![thought("Thinking..."), Message::user("Hello")];
    assert_eq!(groups_of(messages), [(TEXT, 1), (USER, 1)]);
}

#[test]
fn create_reasoning_at_end_of_conversation_is_assistant_text() {
    let messages = vec![Message::user("Hello"), thought("Thinking...")];
    assert_eq!(groups_of(messages), [(USER, 1), (TEXT, 1)]);
}

#[test]
fn create_reasoning_followed_by_non_reasoning_assistant_not_grouped() {
    let messages = vec![
        thought("Thinking..."),
        Message::assistant("Here's my answer."),
    ];
    assert_eq!(groups_of(messages), [(TEXT, 1), (TEXT, 1)]);
}

#[test]
fn create_assistant_with_mixed_reasoning_and_text_not_grouped_as_reasoning() {
    let mixed = Message::new(
        Role::ASSISTANT,
        vec![
            Content::reasoning("Thinking"),
            Content::text("And also speaking"),
        ],
    );
    let messages = vec![mixed, call("c1", "fn"), result("c1", "data")];
    assert_eq!(groups_of(messages), [(TEXT, 1), (CALL, 2)]);
}

#[test]
fn create_empty_contents_assistant_is_assistant_text() {
    let messages = vec![
        Message::new(Role::ASSISTANT, Vec::new()),
        Message::user("Hello"),
    ];
    let mut list = MessageList::from(messages);
    assert_eq!(groups(&mut list), [(TEXT, 1), (USER, 1)]);
    let mark = list.entries()[0].marks.group.as_ref().unwrap();
    assert!(!mark.has_reasoning);
}

/// The id and the number of the group of each message.
fn numbers(list: &MessageList) -> Vec<(String, usize)> {
    let marks = list.entries().iter().map(|entry| &entry.marks.group);
    marks
        .flatten()
        .map(|mark| (mark.id.clone(), mark.index))
        .collect()
}

#[test]
fn update_appends_new_messages_incrementally() {
    let mut list = MessageList::from(vec![Message::user("Q1"), Message::assistant("A1")]);
    annotate(&mut list, None);
    let before = numbers(&list);
    let more = [Message::user("Q2"), Message::assistant("A2")];
    extend(&mut list, more, None);
    let after = numbers(&list);
    assert_eq!(after[..2], before);
    assert_eq!([after[2].1, after[3].1], [2, 3]);
    let expected = [(USER, 1), (TEXT, 1), (USER, 1), (TEXT, 1)];
    assert_eq!(groups(&mut list), expected);
}

#[test]
fn update_incrementally_appends_reasoning_tool_call_group() {
    let mut list = MessageList::from(vec![Message::user("Hello"), Message::assistant("Hi!")]);
    annotate(&mut list, None);
    let before = numbers(&list);
    let arguments = Content::function_call("c1", "search", "{}");
    let more = [
        thought("Let me search"),
        model(arguments),
        result("c1", "found"),
    ];
    extend(&mut list, more, None);
    assert_eq!(numbers(&list)[..2], before);
    assert_eq!(groups(&mut list), [(USER, 1), (TEXT, 1), (CALL, 3)]);
}
