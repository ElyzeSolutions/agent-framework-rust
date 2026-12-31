//! Which turn a group belongs to. A turn starts with a message of a person.

use agent_framework_compaction::{Groups, extend};
use agent_framework_core::transcript::{GroupKind, MessageList};
use agent_framework_core::types::Message;

use super::{CALL, SYSTEM, TEXT, USER};
use crate::talk::{call, hide, result, thought, tool_text};

fn talk(turns: usize) -> MessageList {
    let turn = |number| {
        [
            Message::user(format!("Q{number}")),
            Message::assistant(format!("A{number}")),
        ]
    };
    MessageList::from((1..=turns).flat_map(turn).collect::<Vec<_>>())
}

/// The kind and the turn of each group. Instructions have no turn.
fn turns(groups: &Groups<'_>) -> Vec<(GroupKind, usize)> {
    let talk = groups.iter().filter(|group| group.kind() != SYSTEM);
    talk.map(|group| (group.kind(), group.turn())).collect()
}

#[test]
fn create_assigns_turn_indices_single_turn() {
    let mut list = MessageList::from(vec![
        Message::system("You are helpful."),
        Message::user("Hello"),
        Message::assistant("Hi!"),
    ]);
    let groups = Groups::of(&mut list, None);
    assert_eq!(turns(&groups), [(USER, 1), (TEXT, 1)]);
    assert_eq!((groups.turns(), groups.visible_turns()), (1, 1));
}

#[test]
fn create_assigns_turn_indices_multi_turn() {
    let mut list = MessageList::from(vec![
        Message::system("System prompt."),
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
        Message::assistant("A2"),
        Message::user("Q3"),
    ]);
    let groups = Groups::of(&mut list, None);
    let expected = [(USER, 1), (TEXT, 1), (USER, 2), (TEXT, 2), (USER, 3)];
    assert_eq!(turns(&groups), expected);
    assert_eq!(groups.turns(), 3);
}

#[test]
fn create_turn_spans_tool_call_groups() {
    let mut list = MessageList::from(vec![
        Message::user("What's the weather?"),
        call("call1", "get_weather"),
        tool_text("Sunny"),
        Message::assistant("The weather is sunny!"),
    ]);
    let groups = Groups::of(&mut list, None);
    assert_eq!(turns(&groups), [(USER, 1), (CALL, 1), (TEXT, 1)]);
    assert_eq!(groups.turns(), 1);
}

#[test]
fn get_turn_groups_returns_groups_for_specific_turn() {
    let mut messages = vec![Message::system("System.")];
    messages.extend(talk(2).visible().cloned());
    // Instructions in the middle belong to no turn.
    messages.insert(4, Message::system("More."));
    let mut list = MessageList::from(messages);
    let groups = Groups::of(&mut list, None);
    for turn in [1, 2] {
        let kinds: Vec<_> = groups.of_turn(turn).map(|group| group.kind()).collect();
        assert_eq!(kinds, [USER, TEXT]);
    }
    assert_eq!(groups.of_turn(3).count(), 0);
}

#[test]
fn included_turn_count_reflects_exclusions() {
    let mut list = talk(2);
    hide(&mut list, 0);
    hide(&mut list, 1);
    let groups = Groups::of(&mut list, None);
    assert_eq!((groups.turns(), groups.visible_turns()), (2, 1));

    // A decision of a strategy counts at once.
    let mut list = talk(2);
    let mut groups = Groups::of(&mut list, None);
    groups.exclude(0, "old");
    assert_eq!(groups.visible_turns(), 2);
    groups.exclude(1, "old");
    assert_eq!((groups.turns(), groups.visible_turns()), (2, 1));
}

#[test]
fn total_turn_count_zero_when_no_user_messages() {
    let mut list = MessageList::from(vec![Message::system("System.")]);
    let groups = Groups::of(&mut list, None);
    assert_eq!((groups.turns(), groups.visible_turns()), (0, 0));
}

#[test]
fn included_turn_count_partial_exclusion_still_counts_turn() {
    let mut list = talk(1);
    hide(&mut list, 1);
    let groups = Groups::of(&mut list, None);
    assert_eq!((groups.turns(), groups.visible_turns()), (1, 1));
}

#[test]
fn constructor_with_groups_restores_turn_index() {
    let mut list = MessageList::from(vec![
        Message::user("Q1"),
        Message::assistant("A1"),
        Message::user("Q2"),
        Message::assistant("A2"),
    ]);
    assert_eq!(Groups::of(&mut list, None).turns(), 2);
    // The marks of the groups come from a stored history. A new message gets the next turn.
    let stored: Vec<_> = list
        .entries()
        .iter()
        .map(|entry| {
            let mut message = entry.message.as_ref().clone();
            entry.marks.write(&mut message.additional_properties);
            message
        })
        .collect();
    let mut list = MessageList::from(stored);
    extend(&mut list, [Message::user("Q3")], None);
    let groups = Groups::of(&mut list, None);
    let last = groups.iter().next_back().unwrap();
    assert_eq!((last.kind(), last.turn()), (USER, 3));
}

#[test]
fn constructor_with_groups_without_turn_index_skips_restore() {
    let mut list = MessageList::from(vec![Message::system("Be helpful")]);
    assert_eq!(Groups::of(&mut list, None).len(), 1);
    extend(&mut list, [Message::user("Q1")], None);
    let groups = Groups::of(&mut list, None);
    assert_eq!(turns(&groups), [(USER, 1)]);
    assert_eq!(groups.turns(), 1);
}

#[test]
fn create_mixed_reasoning_and_tool_call_turn_index() {
    let mut list = MessageList::from(vec![
        Message::system("You are helpful."),
        Message::user("Help me"),
        thought("Let me think"),
        call("c1", "helper"),
        result("c1", "done"),
    ]);
    let groups = Groups::of(&mut list, None);
    assert_eq!(turns(&groups), [(USER, 1), (CALL, 1)]);
    let last = groups.iter().next_back().unwrap();
    assert_eq!(last.messages().count(), 3);
}
