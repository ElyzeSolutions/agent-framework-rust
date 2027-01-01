use std::borrow::Cow;

use agent_framework_transcript::{Entry, Origin, unique_call_ids};
use agent_framework_types::{Content, Message, Role};

fn entry(contents: Vec<Content>) -> Entry {
    Entry::new(Message::new(Role::ASSISTANT, contents), Origin::Input)
}

fn call(id: &str) -> Content {
    Content::function_call(id, "look", "{}")
}

fn result(id: &str) -> Content {
    Content::function_result(id, "found")
}

fn ids(entries: &[Entry]) -> Vec<String> {
    let contents = entries.iter().flat_map(|entry| &entry.message.contents);
    let id = |content: &Content| {
        let call = content.as_function_call().map(|call| &call.call_id);
        call.or(content.as_function_result().map(|result| &result.call_id))
            .unwrap()
            .clone()
    };
    contents.map(id).collect()
}

/// An id that comes again after its result is no problem, and neither is a call that the service ran.
#[test]
fn entries_without_two_open_calls_stay_as_they_are() {
    let mut hosted = call("a");
    hosted.as_function_call_mut().unwrap().hosted = true;
    let entries = [
        entry(vec![call("a"), result("a")]),
        entry(vec![call("a"), hosted, call(""), call(""), result("a")]),
    ];
    assert!(matches!(unique_call_ids(&entries), Cow::Borrowed(_)));
}

/// A new id never meets one that the provider made.
#[test]
fn each_open_call_has_an_id_of_its_own() {
    let entries = [
        entry(vec![call("a"), call("a"), call("a-2"), call("a")]),
        entry(vec![result("a"), result("a"), result("a-2"), result("a")]),
    ];
    let unique = ids(&unique_call_ids(&entries));
    assert_eq!(unique[..4], ["a", "a-2", "a-2-2", "a-3"]);
    assert_eq!(unique[..4], unique[4..]);
    assert_eq!(ids(&entries)[1], "a");
}
