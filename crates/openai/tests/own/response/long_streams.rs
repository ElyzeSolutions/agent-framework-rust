//! A long answer costs no more than its length.

use std::time::{Duration, Instant};

use agent_framework_transport::Body;
use serde_json::json;

use crate::answers::{Read, added, body, context, delta, read_parts, read_stream, whole_part};

fn end() -> serde_json::Value {
    json!({"type": "response.completed", "response": {"id": "resp_1", "status": "completed"}})
}

/// Reads the body, and gives the shortest time of some tries. A busy machine makes single tries slow.
fn time(make: impl Fn() -> Read) -> Duration {
    let tries = (0..3).map(|_| {
        let start = Instant::now();
        assert!(make().end.is_ok());
        start.elapsed()
    });
    tries.min().unwrap()
}

/// Ten times the length may cost thirty times the time. A quadratic reader needs a hundred times.
fn check_linear(make: impl Fn(usize) -> Read) {
    let short = time(|| make(1)).max(Duration::from_millis(1));
    let long = time(|| make(10));
    assert!(long < short * 30, "{short:?} became {long:?}");
}

#[test]
fn many_small_pieces() {
    check_linear(|size| {
        let mut events = Vec::new();
        for kind in ["reasoning_text", "output_text"] {
            let pieces = (0..1_000 * size).map(|_| delta(kind, kind, " some words"));
            events.extend(pieces);
            let text = " some words".repeat(1_000 * size);
            events.push(whole_part(kind, kind, "text", &text));
        }
        events.push(added(&json!({
            "type": "function_call",
            "call_id": "call_1",
            "name": "write",
        })));
        let pieces = (0..1_000 * size).map(|_| delta("function_call_arguments", "fc_1", "x"));
        events.extend(pieces);
        events.push(end());
        let read = read_stream(body(&events), context());
        let text = read.answer().text();
        assert_eq!(text.len(), " some words".len() * 1_000 * size);
        read
    });
}

#[test]
fn one_large_event_in_many_parts() {
    check_linear(|size| {
        let text = "x".repeat(200_000 * size);
        let events = [whole_part("output_text", "msg_1", "text", &text), end()];
        let body = body(&events).into_bytes();
        let parts: Vec<_> = body
            .chunks(100)
            .map(|part| Ok(part.to_vec().into()))
            .collect();
        let read = read_parts(Body::stream(futures_util::stream::iter(parts)), context());
        assert_eq!(read.answer().text().len(), text.len());
        read
    });
}

/// The service repeats the tools of the request in these events. No update has a copy of them outside of its raw text.
#[test]
fn events_with_all_tools_of_the_request() {
    let tool = json!({"type": "function", "name": "tool", "description": "x".repeat(1_000)});
    let tools = vec![tool; 1_000];
    let event = |kind: &str, status: &str| {
        json!({
            "type": format!("response.{kind}"),
            "response": {
                "id": "resp_1",
                "status": status,
                "instructions": "y".repeat(100_000),
                "tools": tools,
                "tool_choice": {"type": "allowed_tools", "tools": tools},
            },
        })
    };
    let events = [
        event("created", "in_progress"),
        event("in_progress", "in_progress"),
        event("completed", "completed"),
    ];
    let read = read_stream(body(&events), context());
    assert_eq!(read.updates.len(), 3);
    assert_eq!(read.answer().response_id.as_deref(), Some("resp_1"));
    assert!(serde_json::to_string(read.answer()).unwrap().len() < 1_000);
}
