//! Messages that a store has already.

use std::time::{Duration, Instant};

use agent_framework_agent::new_messages;
use agent_framework_core::types::{Content, Message};

use crate::support::assistant;

#[test]
fn test_filter_new_messages_does_not_serialize_history_outside_possible_overlap() {
    let long = "earlier ".repeat(10_000);
    let mut stored = vec![Message::user(long); 64];
    assert_eq!(new_messages(&stored, &[]), []);
    stored.extend([Message::user("last question"), assistant("last answer")]);
    let incoming = [assistant("last answer"), Message::user("next question")];
    let start = Instant::now();
    // 5 MB of old messages, 5000 times. It needs some minutes when each save looks at all of them.
    for _ in 0..5_000 {
        assert_eq!(new_messages(&stored, &incoming), &incoming[1..]);
    }
    assert!(start.elapsed() < Duration::from_secs(20));
}

#[test]
fn test_filter_new_messages_preserves_repeated_user_turn() {
    let stored = [Message::user("yes"), assistant("first reply")];
    let incoming = [Message::user("yes"), assistant("second reply")];
    assert_eq!(new_messages(&stored, &incoming), incoming);
}

#[test]
fn test_filter_new_messages_preserves_repeated_user_after_unanswered_input() {
    let yes = || Message::user("yes");
    let reply = || assistant("second reply");
    assert_eq!(new_messages(&[yes()], &[yes()]), [yes()]);
    let incoming = [yes(), reply()];
    assert_eq!(new_messages(&[yes()], &incoming), incoming);
    assert_eq!(new_messages(&[reply(), yes()], &[yes()]), [yes()]);

    let known = || yes().with_id("turn-1");
    let edited = [Message::user("edited").with_id("turn-1")];
    assert_eq!(new_messages(&[known()], &[known()]), []);
    assert_eq!(new_messages(&[reply(), known()], &edited), []);
}

#[test]
fn test_filter_new_messages_aligns_partial_replay_with_repeated_content() {
    let stored = [
        Message::user("yes"),
        assistant("first reply"),
        Message::user("yes"),
        assistant("second reply"),
    ];
    let new = [Message::user("yes"), assistant("third reply")];
    let incoming = [&stored[2..], &new].concat();
    assert_eq!(new_messages(&stored, &incoming), new);
}

#[test]
fn test_filter_new_messages_keeps_tool_call_result_pairs_on_replay() {
    let mut call = assistant("");
    call.contents = vec![Content::function_call("call-1", "lookup", "{}")];
    let result = Message::tool(vec![Content::function_result("call-1", "found")]);
    let stored = [Message::user("lookup"), call, result];
    let new = [Message::user("lookup"), assistant("again")];

    let replay = [&stored[..], &new].concat();
    assert_eq!(new_messages(&stored, &replay), new);
    let with_context = [&[Message::system("context")], &stored[..], &new].concat();
    assert_eq!(new_messages(&stored, &with_context), new);
    let end = [&stored[2..], &new].concat();
    assert_eq!(new_messages(&stored, &end), new);
}
