//! The bytes of a stream become events, however the network cuts them.

use agent_framework_core::types::ChatResponse;
use agent_framework_transport::Body;
use serde_json::{Value, json};

use crate::answers::{Read, body, context, delta, read_parts, read_stream, whole_part, with};

/// A text with letters of two, three and four bytes.
const TEXT: &str = "Zürich 東京 🦀";

fn events() -> Vec<Value> {
    vec![
        json!({"type": "response.created", "response": {"id": "resp_1", "status": "in_progress"}}),
        delta("output_text", "msg_1", "Zürich "),
        delta("output_text", "msg_1", "東京 🦀"),
        whole_part("output_text", "msg_1", "text", TEXT),
        json!({"type": "response.completed", "response": with(json!({"id": "resp_1"}))}),
    ]
}

fn check(read: &Read) {
    assert_eq!(read.updates.len(), 5);
    let answer: &ChatResponse = read.answer();
    assert_eq!(answer.text(), TEXT);
    assert_eq!(answer.response_id.as_deref(), Some("resp_1"));
}

fn in_parts(parts: Vec<Vec<u8>>) -> Read {
    let parts = parts.into_iter().map(|part| Ok(part.into()));
    read_parts(Body::stream(futures_util::stream::iter(parts)), context())
}

#[test]
fn an_event_can_be_cut_at_each_byte() {
    for line_end in ["\n", "\r\n", "\r"] {
        let body = body(&events()).replace('\n', line_end).into_bytes();
        for cut in 0..=body.len() {
            let (first, second) = body.split_at(cut);
            check(&in_parts(vec![first.to_vec(), second.to_vec()]));
        }
        check(&in_parts(body.iter().map(|byte| vec![*byte]).collect()));
    }
}

#[test]
fn an_empty_part_changes_nothing() {
    let body = body(&events()).into_bytes();
    let parts = body.chunks(7).flat_map(|part| [Vec::new(), part.to_vec()]);
    check(&in_parts(parts.collect()));
}

#[test]
fn comments_a_byte_order_mark_and_other_fields_are_no_events() {
    let body = body(&events()).replace("event: ", ": keep-alive\n\nid: 7\nretry: 10\nevent:");
    check(&read_stream(format!("\u{feff}{body}"), context()));
}

#[test]
fn the_data_of_one_event_can_have_many_lines() {
    let event = |event: &Value| {
        let text = serde_json::to_string_pretty(event).unwrap();
        let lines: String = text.lines().map(|line| format!("data: {line}\n")).collect();
        lines + "\n"
    };
    let body: String = events().iter().map(event).collect();
    check(&read_stream(body, context()));
}

/// The name of the event replaces a missing type in the JSON.
#[test]
fn the_type_can_be_only_in_the_name_of_the_event() {
    let event = |event: &Value| {
        let mut fields = event.clone();
        let kind = fields.as_object_mut().unwrap().remove("type").unwrap();
        format!("event: {}\ndata: {fields}\n\n", kind.as_str().unwrap())
    };
    let body: String = events().iter().map(event).collect();
    check(&read_stream(body, context()));
}

#[test]
fn the_last_event_needs_no_empty_line() {
    let body = body(&events());
    for body in [body.trim_end(), body.trim_end_matches('\n')] {
        check(&read_stream(body.to_owned(), context()));
    }
    check(&read_stream(format!("{body}data: [DONE]\n\n"), context()));
}
