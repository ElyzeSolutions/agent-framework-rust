//! Tests of the list of messages and of its marks.
#![cfg(test)]

use std::sync::Arc;

use agent_framework_transcript::{
    Change, Entry, GroupKind, GroupMark, Marks, MessageList, Origin, Transcript,
};
use agent_framework_types::Message;
use serde_json::{Value, json};

mod call_ids;
mod kept_marks;

fn run(texts: &[&str]) -> Transcript {
    let mut run = Transcript::new();
    for text in texts {
        run.push(Message::user(*text), Origin::Input);
    }
    run
}

fn texts<'a>(messages: impl Iterator<Item = &'a Message>) -> Vec<String> {
    messages.map(Message::text).collect()
}

fn texts_of(entries: &[Entry]) -> Vec<String> {
    texts(entries.iter().map(|entry| entry.message.as_ref()))
}

#[test]
fn a_change_for_one_call_never_changes_the_run() {
    let run = run(&["a", "b", "c"]);
    let mut call = run.for_call();
    call.change(0, |message| *message = Message::user("changed"));
    call.replace(1, Message::user("other"));
    call.remove(2);
    call.insert(0, Message::system("first"));
    call.push(Message::user("last"));
    call.insert(99, Message::user("end"));
    assert_eq!(
        texts(call.visible()),
        ["first", "changed", "other", "last", "end"]
    );
    assert_eq!(texts_of(run.entries()), ["a", "b", "c"]);
}

/// The new messages stand for the old ones, so they have their pin. And nobody can get the id of an old one.
#[test]
fn messages_in_the_place_of_others_keep_the_pin_and_free_no_id() {
    let mut call = Transcript::new();
    for id in ["a", "b", "c"] {
        let mut message = Message::user(id);
        message.message_id = Some(id.to_owned());
        call.push(message, Origin::Input);
    }
    let mut call = call.for_call();
    call.entries_mut()[1].marks.pinned = true;
    call.replace_range(0..2, [Message::user("one"), Message::user("two")]);
    let pins: Vec<_> = call
        .entries()
        .iter()
        .map(|entry| entry.marks.pinned)
        .collect();
    assert_eq!(pins, [true, true, false]);
    assert_eq!(call.removed_ids().collect::<Vec<_>>(), ["a", "b"]);
    call.replace_range(2..3, [Message::user("three")]);
    assert!(!call.entries()[2].marks.pinned);
}

/// The ids of the messages that are gone stay known: a message that comes later must not get one of them.
#[test]
fn entries_that_a_call_does_not_keep_are_gone_from_it() {
    let mut call = run(&["a", "b", "c", "d"]).for_call();
    let id = |entry: &Entry| entry.message.message_id.clone();
    let gone: Vec<_> = [0, 2]
        .iter()
        .filter_map(|n| id(&call.entries()[*n]))
        .collect();
    let mut seen = Vec::new();
    call.retain(|entry| {
        seen.push(entry.message.text());
        !matches!(seen.last().map(String::as_str), Some("a" | "c"))
    });
    assert_eq!(seen, ["a", "b", "c", "d"]);
    assert_eq!(texts(call.visible()), ["b", "d"]);
    assert_eq!(call.removed_ids().collect::<Vec<_>>(), gone);
}

#[test]
fn a_message_that_takes_the_place_of_another_one_says_so() {
    let run = run(&["a", "b"]);
    let mut call = run.for_call();
    call.replace(0, Message::user("x"));
    call.replace(0, Message::user("y"));
    call.replace(9, Message::user("nowhere"));
    let [new, old] = call.entries() else {
        panic!("two entries")
    };
    assert_eq!(new.key(), None);
    assert_eq!(new.stands_for(), [run.entries()[0].key().unwrap()]);
    assert_eq!(new.origin, Origin::ThisCall);
    assert_eq!(
        (old.key(), old.stands_for()),
        (run.entries()[1].key(), [].as_slice())
    );
}

#[test]
fn messages_can_take_the_place_of_a_range() {
    let run = run(&["a", "b", "c"]);
    let keys: Vec<_> = run
        .entries()
        .iter()
        .map(|entry| entry.key().unwrap())
        .collect();
    let mut call = run.for_call();
    // One becomes two, and one of these joins with the next message.
    call.replace_range(0..1, [Message::user("a1"), Message::user("a2")]);
    call.replace_range(1..3, [Message::user("a2 and b")]);
    assert_eq!(texts(call.visible()), ["a1", "a2 and b", "c"]);
    assert_eq!(call.entries()[0].stands_for(), [keys[0]]);
    assert_eq!(call.entries()[1].stands_for(), [keys[0], keys[1]]);
    assert_eq!(call.entries()[2].key(), Some(keys[2]));
    call.replace_range(1..99, [] as [Message; 0]);
    call.replace_range(9..10, [Message::user("end")]);
    assert_eq!(texts(call.visible()), ["a1", "end"]);
    assert_eq!(call.entries()[1].stands_for(), []);
}

#[test]
fn a_new_message_is_hidden_only_when_all_old_ones_were() {
    let mut call = run(&["a", "b"]).for_call();
    call.entries_mut()[0].marks.exclude("old");
    let mut both = call.clone();
    both.replace_range(0..2, [Message::user("x")]);
    assert_eq!(texts(both.visible()), ["x"]);
    call.replace_range(0..1, [Message::user("x"), Message::user("y")]);
    assert_eq!(texts(call.visible()), ["b"]);
    assert_eq!(
        call.entries()[1].marks.exclude_reason.as_deref(),
        Some("old")
    );
}

#[test]
fn equal_messages_stay_two_messages() {
    let run = run(&["same", "same"]);
    assert_ne!(run.entries()[0].key(), run.entries()[1].key());
}

#[test]
fn a_decision_of_compaction_goes_back_to_the_run() {
    let mut run = run(&["a", "b", "c"]);
    let mut call = run.for_call();
    let (first, second) = (
        call.entries()[0].key().unwrap(),
        call.entries()[1].key().unwrap(),
    );
    let mut hidden = Marks::default();
    hidden.exclude("summarized");
    for key in [first, second] {
        call.record(Change::Marks {
            key,
            marks: hidden.clone(),
        });
    }
    let summary = Message::assistant("a and b").into();
    call.record(Change::Summary {
        before: first,
        message: summary,
        marks: Marks::default(),
    });
    run.apply(call.take_changes());
    assert!(call.take_changes().is_empty());
    assert_eq!(texts_of(run.entries()), ["a and b", "a", "b", "c"]);
    assert_eq!(texts(run.for_call().visible()), ["a and b", "c"]);
    let mut keys: Vec<_> = run
        .entries()
        .iter()
        .map(|entry| entry.key().unwrap())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(keys.len(), 4, "each message has its own key");
}

#[test]
fn marks_keep_their_form_of_the_python_version() {
    let stored = json!({
        "_group": {
            "id": "group_2",
            "kind": "tool_call",
            "index": 2,
            "has_reasoning": true,
            "token_count": 12,
            "token_count_basis": 2,
            "_summarized_by_summary_id": "summary_1",
            "later": [1],
        },
        "_excluded": true,
        "_exclude_reason": "summarized",
        "mine": 1,
    });
    let Value::Object(mut properties) = stored.clone() else {
        panic!("a map")
    };
    let marks = Marks::read(&properties);
    assert!(marks.excluded);
    assert_eq!(marks.group.as_ref().unwrap().token_count, Some(12));
    marks.write(&mut properties);
    assert_eq!(Value::Object(properties), stored);
}

#[test]
fn a_count_of_another_text_and_a_broken_mark_do_not_count() {
    let read = |value: Value| {
        let Value::Object(properties) = value else {
            panic!("a map")
        };
        Marks::read(&properties)
    };
    let group =
        json!({"id": "g", "kind": "user", "index": 0, "has_reasoning": false, "token_count": 12});
    assert_eq!(
        read(json!({"_group": group})).group.unwrap().token_count,
        None
    );
    assert_eq!(
        read(json!({"_group": {"id": 3}, "_excluded": "yes"})),
        Marks::default()
    );
}

#[test]
fn a_message_that_is_visible_again_says_so_in_json() {
    let mut properties = json!({"_excluded": true}).as_object().unwrap().clone();
    Marks::default().write(&mut properties);
    assert_eq!(Value::Object(properties), json!({"_excluded": false}));
    let mut properties = serde_json::Map::new();
    Marks::default().write(&mut properties);
    assert!(properties.is_empty());
    let group = Some(GroupMark::new("group_0", GroupKind::User, 0, false));
    Marks {
        group,
        ..Marks::default()
    }
    .write(&mut properties);
    assert_eq!(properties["_excluded"], json!(false));
}

#[test]
fn a_list_without_a_run_has_no_keys() {
    let list: MessageList = vec![Message::user("a")].into();
    assert_eq!(list.entries()[0].key(), None);
    let mut run = Transcript::new();
    run.extend(list);
    assert!(run.entries()[0].key().is_some());
}

#[test]
fn a_changed_message_loses_its_count_and_a_new_one_its_group() {
    let mut run = run(&["a", "b", "c"]);
    for (index, entry) in run.entries_mut().iter_mut().enumerate() {
        let mut group = GroupMark::new(format!("group_{index}"), GroupKind::User, index, false);
        group.token_count = Some(7);
        entry.marks.group = Some(group);
    }
    run.entries_mut()[1].marks.exclude("truncation");
    let mut call = run.for_call();
    call.change(0, |message| *message = Message::user("a much longer text"));
    call.replace(1, Message::user("other"));
    let [changed, replaced, same] = call.entries() else {
        panic!("three entries")
    };
    assert!(changed.is_changed());
    let group = changed.marks.group.as_ref().unwrap();
    assert_eq!((group.id.as_str(), group.token_count), ("group_0", None));
    assert_eq!(replaced.marks.group, None);
    assert!(replaced.is_excluded(), "a hidden message stays hidden");
    assert!(!same.is_changed());
    assert_eq!(same.marks.group.as_ref().unwrap().token_count, Some(7));
    assert!(!run.for_call().entries()[0].is_changed());
}

#[test]
fn an_id_of_compaction_goes_back_to_the_run() {
    let mut run = run(&["a", "b"]);
    let key = run.entries()[1].key().unwrap();
    let message = Arc::new(Message::user("b").with_id("msg_1"));
    run.apply(vec![Change::Message { key, message }]);
    assert_eq!(run.entries()[0].message.message_id, None);
    assert_eq!(
        run.entries()[1].message.message_id.as_deref(),
        Some("msg_1")
    );
}

#[test]
fn many_summaries_keep_their_places() {
    let texts: Vec<_> = (0..2_000).map(|index| index.to_string()).collect();
    let mut run = run(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    let changes = run.entries().iter().rev().map(|entry| Change::Summary {
        before: entry.key().unwrap(),
        message: Message::assistant(format!("before {}", entry.message.text())).into(),
        marks: Marks::default(),
    });
    let changes = changes.collect();
    run.apply(changes);
    assert_eq!(run.entries().len(), 4_000);
    for (index, pair) in run.entries().chunks(2).enumerate() {
        assert_eq!(
            texts_of(pair),
            [format!("before {index}"), index.to_string()]
        );
    }
}

/// Middleware knows a message by its key, so a key must never come a second time.
#[test]
fn a_run_that_starts_again_gives_no_old_key() {
    let mut run = Transcript::new();
    let old = run.push(Message::user("one"), Origin::Input);
    let list = run.for_call();
    run.clear();
    run.extend(list);
    let late = run.push(Message::user("two"), Origin::Late);
    let again = run.entries()[0].key().unwrap();
    assert!(old != again && old != late && again != late);
}
