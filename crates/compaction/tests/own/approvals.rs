//! Requests of a tool for the approval of a person, and the answers.

use agent_framework_compaction::{
    ToolResultCompactionStrategy, annotate, approval_pairs, open_approvals,
};
use agent_framework_core::transcript::MessageList;
use agent_framework_core::types::{Content, Message, Role};

use crate::talk::{answer, calls, hidden};

fn call(id: &str) -> Content {
    Content::function_call(id, "look", "{}")
}

/// The model calls a tool, and the program asks for an approval in the same message.
fn asks(id: &str) -> Message {
    Message::new(
        Role::ASSISTANT,
        vec![call(id), Content::approval_request(id, call(id))],
    )
}

fn approves(id: &str, call: Option<Content>) -> Message {
    Message::new(Role::USER, vec![Content::approval_response(id, true, call)])
}

/// The place of the first message of each group, for each message.
fn groups(messages: &[Message]) -> Vec<usize> {
    let mut list = MessageList::from(messages.to_vec());
    annotate(&mut list, None);
    let ids: Vec<_> = list
        .entries()
        .iter()
        .map(|entry| entry.marks.group.as_ref().unwrap().id.clone())
        .collect();
    ids.iter()
        .map(|id| ids.iter().position(|other| other == id).unwrap())
        .collect()
}

#[test]
fn a_second_round_with_the_same_call_id_has_its_own_answer() {
    let round = || {
        let answered = approves("a", Some(call("a")));
        [asks("a"), Message::user("wait"), answered, answer("a")]
    };
    let messages = [round(), round()].concat();
    assert_eq!(approval_pairs(&messages), [(0, 2), (4, 6)]);
    assert_eq!(groups(&messages), [0, 1, 0, 0, 4, 5, 4, 4]);
    // One answer more belongs to nothing.
    let more = [&messages[..], &[approves("a", Some(call("a")))]].concat();
    assert_eq!(approval_pairs(&more), [(0, 2), (4, 6)]);
}

#[test]
fn an_answer_without_the_call_finds_its_request() {
    let request = Message::new(
        Role::ASSISTANT,
        vec![Content::approval_request("r", call("a"))],
    );
    let messages = [
        calls(&["a"]),
        request,
        Message::user("wait"),
        approves("r", None),
        answer("a"),
        Message::user("next"),
    ];
    assert_eq!(approval_pairs(&messages), [(1, 3)]);
    assert_eq!(groups(&messages), [0, 0, 2, 0, 0, 5]);
    // The person answered and the tool did its work. So the group is finished.
    let mut list = MessageList::from(messages.to_vec());
    assert!(ToolResultCompactionStrategy::new(0).compact_now(&mut list));
    assert_eq!(hidden(list.entries()), [1, 2, 4, 5]);
}

#[test]
fn a_call_that_only_the_request_has_is_open_until_its_result() {
    let request = Content::approval_request("a", call("a"));
    let mut messages = vec![
        Message::new(Role::ASSISTANT, vec![call("b"), request]),
        answer("b"),
        Message::user("wait"),
        approves("a", Some(call("a"))),
    ];
    let compacted = |messages: &[Message]| {
        let mut list = MessageList::from(messages.to_vec());
        ToolResultCompactionStrategy::new(0).compact_now(&mut list);
        hidden(list.entries())
    };
    // The person said yes, and the tool did not start yet.
    assert_eq!(compacted(&messages), [0; 0]);
    messages.push(answer("a"));
    assert_eq!(groups(&messages), [0, 0, 2, 0, 0]);
    assert_eq!(compacted(&messages), [1, 2, 4, 5]);
}

/// The first round is finished. So the second one has a call of its own, that only the request has.
#[test]
fn a_request_with_the_call_id_of_a_finished_call_is_a_new_call() {
    let request = || Content::approval_request("r", call("a"));
    let alone = [
        calls(&["a"]),
        answer("a"),
        Message::new(Role::ASSISTANT, vec![request()]),
        Message::user("wait"),
        approves("r", None),
        answer("a"),
    ];
    assert_eq!(groups(&alone), [0, 0, 2, 3, 2, 2]);

    let mut messages = vec![
        calls(&["a"]),
        answer("a"),
        Message::new(Role::ASSISTANT, vec![call("b"), request()]),
        answer("b"),
        Message::user("wait"),
        approves("r", None),
    ];
    let compacted = |messages: &[Message]| {
        let mut list = MessageList::from(messages.to_vec());
        ToolResultCompactionStrategy::new(0).compact_now(&mut list);
        let ids = list.entries().iter().filter(|entry| !entry.is_excluded());
        ids.flat_map(|entry| &entry.message.contents)
            .filter(|content| content.as_function_call().is_some())
            .count()
    };
    // The person said yes, and the second call has no result yet. Only the first round is finished.
    assert_eq!(compacted(&messages), 1);
    messages.push(answer("a"));
    assert_eq!(groups(&messages), [0, 0, 2, 2, 4, 2, 2]);
    assert_eq!(compacted(&messages), 0);
}

#[test]
fn a_request_is_open_until_somebody_answers_it() {
    let yes = |id| approves(id, Some(call(id)));
    let two = Message::new(
        Role::ASSISTANT,
        [asks("c").contents, asks("d").contents].concat(),
    );
    let messages = [asks("a"), Message::user("wait"), asks("b"), yes("a"), two];
    assert_eq!(open_approvals(&messages), [2, 4]);
    // One of two answers is not enough.
    let more = [&messages[..], &[yes("b"), yes("c")]].concat();
    assert_eq!(open_approvals(&more), [4]);
    // The same request again, before or after its answer, opens nothing.
    let again = [asks("a"), asks("a"), yes("a"), asks("a")];
    assert_eq!(open_approvals(&again[..2]), [0]);
    assert_eq!(open_approvals(&again), [0; 0]);
    // A person cannot ask for an approval, and an answer without a request changes nothing.
    let mut odd = asks("a");
    odd.role = Role::USER;
    assert_eq!(open_approvals(&[odd, yes("z")]), [0; 0]);
}
