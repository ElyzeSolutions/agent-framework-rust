//! The service pauses a long answer, and the client asks it to go on.

use agent_framework_core::types::{ErrorKind, FinishReason, UsageDetails};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{close_block, delta, open_block, text_events, turn};
use crate::requests::{Service, builder, client_of, events_text, hello, message, send, whole};

fn paused(block: Value) -> Value {
    message(json!([block]), "pause_turn")
}

fn said(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

#[test]
fn the_tokens_of_all_parts_count() {
    let service = Service::answers([
        paused(said("one ")),
        message(json!([said("two")]), "end_turn"),
    ]);
    let answer = send(&client_of(&service), whole(hello(<_>::default()))).unwrap();
    assert_eq!(answer.finish_reason, Some(FinishReason::STOP));
    let usage = answer.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::INPUT), Some(20));
    assert_eq!(usage.get(UsageDetails::OUTPUT), Some(10));
}

#[test]
fn a_program_can_take_the_paused_answer() {
    let service = Service::answers([paused(said("one"))]);
    let builder = builder().model("m").transport(service.clone());
    let client = builder.max_continuations(0).build().unwrap();
    let answer = send(&client, whole(hello(<_>::default()))).unwrap();
    assert_eq!(answer.finish_reason.unwrap().as_str(), "pause_turn");
    assert_eq!(service.requests().len(), 1);
}

/// A block of a new type goes back exactly as it came, so the service can go on.
#[test]
fn an_unknown_block_goes_back_as_it_came() {
    let block = json!({"type": "new_tool_result", "id": "x_1", "deep": {"a": [1, null]}});
    let last = message(json!([said("done")]), "end_turn");
    let service = Service::answers([paused(block.clone()), last]);
    send(&client_of(&service), whole(hello(<_>::default()))).unwrap();
    assert_eq!(
        service.bodies()[1]["messages"][1]["content"],
        json!([block])
    );
}

/// The client did not understand a part of the answer. So it does not say that this was all.
#[test]
fn an_answer_with_an_unknown_part_does_not_go_on() {
    let events = [
        open_block(0, said("")),
        delta(0, json!({"type": "new_delta", "value": 1})),
        close_block(0),
    ];
    let service = Service::streams([turn("msg_1", &events, "pause_turn")]);
    let answer = send(&client_of(&service), hello(<_>::default())).unwrap();
    assert_eq!(answer.finish_reason.unwrap().as_str(), "pause_turn");
    assert_eq!(service.requests().len(), 1);
}

#[test]
fn an_error_of_the_second_request_ends_the_answer() {
    let first = events_text(&turn("msg_1", &text_events(0, "one"), "pause_turn"));
    let error = json!({"error": {"type": "overloaded_error", "message": "busy"}}).to_string();
    let status = StatusCode::from_u16(529).unwrap();
    let service = Service::texts([(StatusCode::OK, first), (status, error)]);
    let error = send(&client_of(&service), hello(<_>::default())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.to_string().contains("busy"));
}
