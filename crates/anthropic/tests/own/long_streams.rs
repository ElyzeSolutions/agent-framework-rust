//! A long answer and a long conversation cost no more than their length.

use std::time::{Duration, Instant};

use agent_framework_anthropic::response::{AnswerContext, read_events};
use agent_framework_core::types::{Content, Message};
use agent_framework_transport::Body;
use bytes::Bytes;
use serde_json::json;

use crate::answers::{close_block, collect, delta, input_delta, open_block, stream_blocks};
use crate::requests::{assistant, events_text, prepare, run, tool_message};

/// Ten times the length may cost thirty times the time. A quadratic reader needs a hundred times.
fn check_linear(work: impl Fn(usize)) {
    // A busy machine makes single tries slow.
    let time = |size| {
        let tries = (0..3).map(|_| {
            let start = Instant::now();
            work(size);
            start.elapsed()
        });
        tries.min().unwrap()
    };
    let short = time(1).max(Duration::from_millis(1));
    let long = time(10);
    assert!(long < short * 30, "{short:?} became {long:?}");
}

#[test]
fn many_small_pieces() {
    check_linear(|size| {
        let count = 1_000 * size;
        let mut events = vec![open_block(0, json!({"type": "text", "text": ""}))];
        events.extend((0..count).map(|_| delta(0, json!({"type": "text_delta", "text": "word,"}))));
        events.push(close_block(0));
        events.push(open_block(1, json!({"type": "new_block"})));
        events.extend((0..count).map(|_| input_delta(1, "1")));
        events.push(close_block(1));
        let read = stream_blocks(&events, "end_turn");
        assert_eq!(read.answer().text().len(), 5 * count);
    });
}

#[test]
fn one_large_event_in_many_parts() {
    check_linear(|size| {
        let text = "x".repeat(200_000 * size);
        let blocks = [
            open_block(0, json!({"type": "text", "text": text})),
            close_block(0),
        ];
        let body = events_text(&crate::answers::around(&blocks, "end_turn"));
        let parts: Vec<_> = body
            .as_bytes()
            .chunks(100)
            .map(|part| Ok(Bytes::copy_from_slice(part)))
            .collect();
        let body = Body::stream(futures_util::stream::iter(parts));
        let read = run(async { collect(read_events(body, AnswerContext::default())).await });
        assert_eq!(read.answer().text().len(), text.len());
    });
}

#[test]
fn a_long_conversation() {
    check_linear(|size| {
        let mut messages = vec![Message::user("start")];
        for number in 0..300 * size {
            let id = format!("call_{number}");
            messages.push(assistant(vec![Content::function_call(&id, "find", "{}")]));
            messages.push(tool_message(vec![Content::function_result(&id, "found")]));
        }
        let body = prepare(messages, <_>::default()).unwrap();
        assert_eq!(body.messages.len(), 1 + 600 * size);
    });
}
