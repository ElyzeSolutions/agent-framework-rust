//! Calls that arrive in pieces.

use std::collections::{BTreeMap, HashSet};

use agent_framework_core::types::{Content, FunctionCall};
use serde_json::{Value, json};

use crate::answers::Read;
use crate::completions::{choice, chunk, stream, update};

fn calls<'a>(contents: impl IntoIterator<Item = &'a Content>) -> Vec<(&'a Content, FunctionCall)> {
    let contents = contents.into_iter();
    contents
        .filter_map(|it| Some((it, it.as_function_call()?.clone())))
        .collect()
}

fn pieces(read: &Read) -> Vec<(&Content, FunctionCall)> {
    calls(read.updates.iter().flat_map(|it| &it.contents))
}

fn final_calls(read: &Read) -> Vec<FunctionCall> {
    let messages = read.answer().messages.iter();
    let calls = calls(messages.flat_map(|it| &it.contents));
    calls.into_iter().map(|(_, call)| call).collect()
}

fn number(content: &Content, name: &str) -> i64 {
    content.additional_properties[name].as_i64().unwrap()
}

fn opening(index: i64, id: &str, name: &str, arguments: &str) -> Value {
    let function = json!({"name": name, "arguments": arguments});
    json!({"index": index, "id": id, "type": "function", "function": function})
}

fn more(index: i64, arguments: &str) -> Value {
    json!({"index": index, "type": "function", "function": {"arguments": arguments}})
}

fn choices(all: &[&[Value]]) -> Value {
    let choice = |(index, calls): (usize, &&[Value])| json!({"index": index, "delta": {"tool_calls": calls}, "finish_reason": null});
    let choices: Vec<_> = all.iter().enumerate().map(choice).collect();
    chunk(json!({"choices": choices}))
}

#[test]
fn test_streaming_tool_call_preserves_choice_local_index_scope() {
    let update = update(choices(&[
        &[opening(0, "call-a", "first", "")],
        &[opening(0, "call-b", "second", "")],
    ]));
    let calls = calls(&update.contents);
    let read = |name| {
        calls
            .iter()
            .map(|it| number(it.0, name))
            .collect::<Vec<_>>()
    };
    assert_eq!(read("tool_call_index"), [0, 0]);
    assert_eq!(read("tool_call_choice_index"), [0, 1]);
}

#[test]
fn test_streaming_tool_call_identity_is_request_local_and_scoped_by_choice_index() {
    let id = "reused-provider-id";
    let answer = || {
        stream(&[
            choices(&[
                &[
                    opening(0, id, "first", "{\"a\":"),
                    opening(1, id, "second", "{\"b\":"),
                ],
                &[opening(0, id, "third", "{\"c\":")],
            ]),
            choices(&[&[more(0, "1}"), more(1, "2}")], &[more(0, "3}")]]),
        ])
    };
    let mut seen = HashSet::new();
    for _ in 0..2 {
        let read = answer();
        let mut by_place: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for (content, call) in pieces(&read) {
            let place = (
                number(content, "tool_call_choice_index"),
                number(content, "tool_call_index"),
            );
            by_place.entry(place).or_default().push(call);
        }
        let places: Vec<_> = by_place.keys().copied().collect();
        assert_eq!(places, [(0, 0), (0, 1), (1, 0)]);
        for calls in by_place.values() {
            let [first, second] = calls.as_slice() else {
                panic!("{calls:?}")
            };
            assert_eq!(first.id, second.id);
            assert_eq!((&*first.call_id, &*second.call_id), (id, id));
            seen.insert(first.id.clone().unwrap());
        }
        let calls = final_calls(&read);
        let calls: Vec<_> = calls
            .iter()
            .map(|it| (&*it.name, &*it.call_id, Value::Object(it.arguments_map())))
            .collect();
        let expected = [
            ("first", id, json!({"a": 1})),
            ("second", id, json!({"b": 2})),
            ("third", id, json!({"c": 3})),
        ];
        assert_eq!(calls, expected);
    }
    // Two requests with three calls each: no id came twice.
    assert_eq!(seen.len(), 6);
}

#[test]
fn test_streaming_tool_call_adopts_late_provider_id_without_changing_occurrence() {
    let first = json!({
        "index": 0,
        "type": "function",
        "function": {"name": "lookup", "arguments": "{\"value\":"},
    });
    let mut second = more(0, "1}");
    second["id"] = "late-service-id".into();
    let read = stream(&[
        choice(json!({"delta": {"tool_calls": [first]}, "finish_reason": null})),
        choice(json!({"delta": {"tool_calls": [second]}, "finish_reason": "tool_calls"})),
    ]);
    let pieces: Vec<_> = pieces(&read).into_iter().map(|it| it.1).collect();
    let [first, second] = pieces.as_slice() else {
        panic!("{pieces:?}")
    };
    assert!(first.id.is_some());
    assert_eq!(first.id, second.id);
    assert_eq!((&*first.call_id, &*second.call_id), ("", "late-service-id"));
    let [call] = <[_; 1]>::try_from(final_calls(&read)).unwrap();
    assert_eq!(call.id, first.id);
    assert_eq!((&*call.call_id, &*call.name), ("late-service-id", "lookup"));
    assert_eq!(Value::Object(call.arguments_map()), json!({"value": 1}));
}
