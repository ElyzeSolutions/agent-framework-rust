//! Pieces of calls that say little about the call to which they belong.

use std::time::{Duration, Instant};

use agent_framework_core::types::{ChatResponse, FunctionCall};
use serde_json::{Value, json};

use crate::service::{call, event, stream_of};

fn answer(pieces: Vec<Value>) -> ChatResponse {
    let events = pieces
        .into_iter()
        .map(|piece| event(json!({"tool_calls": [piece]}), None));
    stream_of(events.chain([event(json!({}), Some("tool_calls"))])).1
}

fn calls(answer: &ChatResponse) -> Vec<&FunctionCall> {
    let contents = answer.messages[0].contents.iter();
    contents
        .map(|content| content.as_function_call().unwrap())
        .collect()
}

fn text(call: &FunctionCall) -> (&str, String) {
    (&call.name, Value::from(call.arguments_map()).to_string())
}

#[test]
fn a_piece_without_index_and_id_belongs_to_the_last_call() {
    let answer = answer(vec![
        call("one", json!(r#"{"a""#), Some("aaaaaaaa1"), None),
        call("", json!(":1}"), Some("null"), None),
        call("two", json!(r#"{"b""#), Some("aaaaaaaa2"), None),
        call("", json!(":2}"), None, None),
        call("", json!(""), Some("aaaaaaaa1"), None),
    ]);
    let calls = calls(&answer);
    let texts: Vec<_> = calls.iter().map(|call| text(call)).collect();
    let expected = [
        ("one", r#"{"a":1}"#.to_owned()),
        ("two", r#"{"b":2}"#.to_owned()),
    ];
    assert_eq!(texts, expected);
}

/// Two calls with an empty id would get the same result.
#[test]
fn a_call_without_an_id_gets_one_that_mistral_takes() {
    let answer = answer(vec![
        call("one", json!("{}"), Some("null"), Some(0)),
        call("two", json!("{}"), None, Some(1)),
    ]);
    let calls = calls(&answer);
    assert_ne!(calls[0].call_id, calls[1].call_id);
    for call in calls {
        assert_eq!(call.call_id.len(), 9);
        assert!(
            call.call_id
                .chars()
                .all(|letter| letter.is_ascii_alphanumeric())
        );
    }
}

#[test]
fn an_object_in_the_place_of_a_text_wins() {
    let answer = answer(vec![
        call("one", json!(""), Some("aaaaaaaa1"), Some(0)),
        call("", json!({"a": 1}), None, Some(0)),
        call("", json!({"b": 2}), None, Some(0)),
    ]);
    assert_eq!(
        text(calls(&answer)[0]),
        ("one", r#"{"a":1,"b":2}"#.to_owned())
    );
}

#[test]
fn strange_pieces_do_no_harm() {
    let strange = vec![
        json!(null),
        json!(1),
        json!({"function": "x"}),
        json!({"id": "x"}),
    ];
    assert_eq!(answer(strange).messages.len(), 0);
}

#[test]
fn many_calls_and_many_pieces_take_linear_time() {
    let start = Instant::now();
    let id = |index: u32| format!("{index:09}");
    let begin = (0..5_000).map(|index| call("f", json!("{\"a\":"), Some(&id(index)), Some(index)));
    let end = (0..5_000).map(|index| call("", json!("1}"), None, Some(index)));
    let grow = (0..50_000).map(|_| call("", json!(" "), None, Some(5_000)));
    let last = [call("g", json!("{"), Some("last00000"), Some(5_000))];
    let answer = answer(begin.chain(last).chain(grow).chain(end).collect());
    assert_eq!(calls(&answer).len(), 5_001);
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn late_id_identifies_following_argument_fragments() {
    let result = answer(vec![
        call("send", json!("{"), None, Some(0)),
        call("", json!(r#""n":"#), Some("aaaaaaaa1"), Some(0)),
        call("", json!("1}"), Some("aaaaaaaa1"), None),
    ]);
    let calls = calls(&result);
    assert_eq!(calls.len(), 1);
    assert_eq!(text(calls[0]), ("send", r#"{"n":1}"#.to_owned()));
}

#[test]
fn a_late_number_finds_its_call() {
    let result = answer(vec![
        call("send", json!("{"), Some("aaaaaaaa1"), None),
        call("", json!(r#""n":"#), Some("aaaaaaaa1"), Some(0)),
        call("", json!("1}"), None, Some(0)),
    ]);
    let found = calls(&result);
    assert_eq!(found.len(), 1);
    assert_eq!(text(found[0]), ("send", r#"{"n":1}"#.to_owned()));
}

/// The number wins, also when a service gives two calls one id.
#[test]
fn calls_with_different_numbers_do_not_mix() {
    let pieces = [
        call("a", json!("{"), Some("aaaaaaaa1"), Some(0)),
        call("b", json!("["), Some("aaaaaaaa1"), Some(1)),
        call("", json!("}"), None, Some(0)),
        call("", json!("]"), None, Some(1)),
    ];
    let pieces = pieces.map(|piece| event(json!({"tool_calls": [piece]}), None));
    let events = pieces
        .into_iter()
        .chain([event(json!({}), Some("tool_calls"))]);
    let updates = stream_of(events).0;
    let contents = updates.iter().flat_map(|update| &update.contents);
    let calls = contents.filter_map(|content| content.as_function_call());
    let calls: Vec<_> = calls
        .map(|call| (&*call.name, call.arguments.clone().unwrap()))
        .collect();
    assert_eq!(calls, [("a", "{}".into()), ("b", "[]".into())]);
}
