//! The marks that a program sets: pinned, the turn, and the end of a part for the cache.

use agent_framework_transcript::{Marks, Origin, Transcript};
use agent_framework_types::Message;
use serde_json::{Value, json};

fn stored(marks: &Marks, mut message: Message) -> Value {
    marks.write(&mut message.additional_properties);
    serde_json::to_value(message).unwrap()
}

#[test]
fn a_stored_message_keeps_the_marks_of_the_program() {
    let marks = Marks {
        pinned: true,
        turn: Some("turn_1".to_owned()),
        cache_point: true,
        ..Marks::default()
    };
    let line = stored(&marks, Message::user("Only Geneva."));
    assert_eq!(
        line["additional_properties"],
        json!({"_pinned": true, "_turn": "turn_1", "_cache_point": true})
    );
    let restored: Message = serde_json::from_value(line.clone()).unwrap();
    let mut run = Transcript::new();
    run.push(restored.clone(), Origin::History("store".into()));
    let call = run.for_call();
    assert_eq!(call.entries()[0].marks, marks);
    assert_eq!(stored(&marks, restored), line);
}

#[test]
fn a_mark_without_a_value_is_not_in_json() {
    let line = stored(&Marks::default(), Message::user("Hello"));
    assert_eq!(line["additional_properties"], json!({}));
}

#[test]
fn a_message_that_is_not_pinned_any_more_loses_the_mark() {
    let message = Message::user("a")
        .with_property("_pinned", true)
        .with_property("_cache_point", true)
        .with_property("mine", 1);
    let mut marks = Marks::read(&message.additional_properties);
    assert!(marks.pinned && marks.cache_point);
    (marks.pinned, marks.cache_point) = (false, false);
    let line = stored(&marks, message);
    assert_eq!(line["additional_properties"], json!({"mine": 1}));
}

#[test]
fn a_pinned_message_says_so_to_a_strategy() {
    let mut run = Transcript::new();
    for (text, pinned) in [("a", false), ("limit", true), ("b", false)] {
        run.push(Message::user(text), Origin::Input);
        run.entries_mut().last_mut().unwrap().marks.pinned = pinned;
    }
    let mut call = run.for_call();
    for entry in call.entries_mut() {
        if !entry.marks.pinned {
            entry.marks.exclude("truncation");
        }
    }
    let texts: Vec<_> = call.visible().map(Message::text).collect();
    assert_eq!(texts, ["limit"]);
}
