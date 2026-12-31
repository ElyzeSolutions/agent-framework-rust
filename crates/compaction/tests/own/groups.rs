//! Which messages stay together.

use agent_framework_compaction::{
    Groups, Phase, SlidingWindowStrategy, ToolResultCompactionStrategy, annotate, annotate_from,
    apply_compaction, extend, group_messages, token_text,
};
use agent_framework_core::Compaction;
use agent_framework_core::transcript::{CharacterEstimate, MessageList, Tokenizer};
use agent_framework_core::types::{Content, Message, Role};

use serde_json::{Value, json};

use crate::talk::{answer, calls, hidden, texts, thought};

fn assistant(content: Content) -> Message {
    Message::new(Role::ASSISTANT, vec![content])
}

fn content(json: Value) -> Content {
    serde_json::from_value(json).unwrap()
}

#[test]
fn a_hosted_result_in_a_later_message_belongs_to_its_call() {
    let pairs = [
        (
            Content::mcp_call("1", "server", "find", "{}"),
            Content::mcp_result("1", "found"),
        ),
        (
            Content::shell_call("1", ["ls"]),
            content(json!({"type": "shell_tool_result", "call_id": "1"})),
        ),
        (
            content(json!({"type": "code_interpreter_tool_call", "call_id": "1"})),
            content(json!({"type": "code_interpreter_tool_result", "call_id": "1"})),
        ),
        (
            content(json!({"type": "image_generation_tool_call", "image_id": "1"})),
            content(json!({"type": "image_generation_tool_result", "image_id": "1"})),
        ),
    ];
    for (call, result) in pairs {
        let messages = vec![
            Message::user("u"),
            assistant(call),
            Message::assistant("wait"),
            assistant(result),
        ];
        let mut list = MessageList::from(messages);
        let groups = Groups::of(&mut list, None);
        let sizes: Vec<_> = groups
            .iter()
            .map(|group| group.messages().count())
            .collect();
        assert_eq!(sizes, [1, 2, 1]);
    }
}

#[test]
fn a_new_result_shows_its_hidden_call_again() {
    let mut list = MessageList::from(vec![Message::user("u"), calls(&["a", "b"]), answer("a")]);
    annotate(&mut list, None);
    for entry in &mut list.entries_mut()[1..] {
        entry.marks.exclude("old");
    }
    list.push(answer("b"));
    annotate(&mut list, None);
    assert_eq!(hidden(list.entries()), [0; 0]);
}

#[test]
fn reasoning_between_two_calls_belongs_to_the_second_one() {
    let mut list = MessageList::from(vec![calls(&["waits"]), thought("first"), thought("second")]);
    annotate(&mut list, None);
    list.push(calls(&["a"]));
    list.push(answer("a"));
    let groups = Groups::of(&mut list, None);
    let sizes: Vec<_> = groups
        .iter()
        .map(|group| group.messages().count())
        .collect();
    assert_eq!(sizes, [1, 4]);
}

#[tokio::test]
async fn a_call_that_waits_keeps_its_place() {
    let function = || Content::function_call("c", "delete", "{}");
    let waits = [
        vec![assistant(function())],
        vec![calls(&["c", "d"]), answer("d")],
        vec![
            assistant(function()),
            assistant(Content::approval_request("r", function())),
        ],
    ];
    for messages in waits {
        let mut list = MessageList::from(messages.clone());
        assert!(!ToolResultCompactionStrategy::new(0).compact_now(&mut list));
        assert_eq!(list.visible().count(), messages.len());
    }
}

#[test]
fn a_late_answer_of_a_person_joins_the_group_of_the_request() {
    let call = || Content::function_call("c", "delete", "{}");
    let mut list = MessageList::from(vec![
        assistant(call()),
        assistant(Content::approval_request("r", call())),
        Message::user("What does it delete?"),
        Message::assistant("One file."),
    ]);
    annotate(&mut list, None);
    list.push(Message::new(
        Role::USER,
        vec![Content::approval_response("r", true, Some(call()))],
    ));
    let from = list.len() - 1;
    annotate_from(&mut list, from, None);
    extend(&mut list, vec![answer("c")], None);

    let id = |place: usize| {
        list.entries()[place]
            .marks
            .group
            .as_ref()
            .unwrap()
            .id
            .clone()
    };
    assert_eq!([id(1), id(4), id(5)], [id(0), id(0), id(0)]);
    assert_ne!(id(2), id(0));
}

#[test]
fn groups_are_the_same_with_and_without_a_list() {
    let messages = vec![
        Message::system("s"),
        Message::user("u"),
        calls(&["a"]),
        answer("a"),
        Message::assistant("done"),
    ];
    let spans = group_messages(&messages);
    let places: Vec<_> = spans.iter().map(|span| (span.first, span.last)).collect();
    assert_eq!(places, [(0, 0), (1, 1), (2, 3), (4, 4)]);
    assert_eq!(spans[2].group_id, "group_index_2");
}

#[test]
fn messages_with_the_same_id_never_share_a_group() {
    let twin = |text: &str| Message {
        message_id: Some("m".to_owned()),
        ..Message::user(text)
    };
    let mut list = MessageList::from(vec![twin("a"), twin("b"), twin("c")]);
    assert_eq!(Groups::of(&mut list, None).len(), 3);
    assert!(
        SlidingWindowStrategy::new(1)
            .unwrap()
            .compact_now(&mut list)
    );
    assert_eq!(texts(&list), ["c"]);
}

#[test]
fn a_message_has_the_same_number_of_tokens_as_in_python() {
    // The number is from Python 1.29.0.
    let message = Message {
        message_id: Some("msg_0".to_owned()),
        ..Message::user("hello")
    };
    assert_eq!(CharacterEstimate.count(&token_text(&message)), 29);
}

#[tokio::test]
async fn hidden_messages_stay_hidden_without_a_strategy() {
    let mut list = MessageList::from(vec![Message::user("a"), Message::user("b")]);
    list.entries_mut()[0].marks.exclude("old");
    let outcome = apply_compaction(&mut list, &Compaction::default(), Phase::InRun)
        .await
        .unwrap();
    assert!(!outcome.changed);
    assert_eq!((outcome.messages_before, outcome.messages_after), (1, 1));
    assert_eq!(texts(&list), ["b"]);
}

#[test]
fn several_thoughts_that_come_before_their_call_belong_to_it() {
    let messages = [
        Message::user("q"),
        thought("one"),
        thought("two"),
        calls(&["a"]),
        answer("a"),
    ];
    let mut list = MessageList::default();
    for message in messages {
        extend(&mut list, vec![message], None);
    }
    let ids: Vec<_> = list
        .entries()
        .iter()
        .map(|entry| entry.marks.group.as_ref().unwrap().id.as_str())
        .collect();
    assert!(ids[2..].iter().all(|id| *id == ids[1]), "{ids:?}");
}
