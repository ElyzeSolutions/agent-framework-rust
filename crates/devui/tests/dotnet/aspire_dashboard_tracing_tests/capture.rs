//! The id of a response in the bytes that go by.

use agent_framework_devui::gather::{AnswerCapture, EventCapture};

fn answer(json: &str, size: usize) -> Option<String> {
    let mut capture = AnswerCapture::default();
    for part in json.as_bytes().chunks(size) {
        capture.read(part);
    }
    capture.finish()
}

fn events(parts: &[&str]) -> Option<String> {
    let mut capture = EventCapture::default();
    for part in parts {
        capture.read(part.as_bytes());
    }
    capture.id().map(str::to_owned)
}

#[test]
fn json_response_id_capture_fragmented_body_only_captures_valid_top_level_id() {
    let cases = [
        (r#"{"id":"resp_valid","output":[]}"#, Some("resp_valid")),
        (
            r#"{"output":[{"id":"nested"}],"id":"resp_outer"}"#,
            Some("resp_outer"),
        ),
        (r#"{"output":[{"id":"nested"}]}"#, None),
        (r#"{"id":"resp_invalid",not-json}"#, None),
        (r#"{"id":"resp_incomplete""#, None),
        (r#"[{"id":"resp_array"}]"#, None),
        (r#"{"id":42}"#, None),
        (r#"{"id":""}"#, None),
    ];
    for (json, id) in cases {
        assert_eq!(answer(json, 1).as_deref(), id, "{json}");
    }
}

#[test]
fn json_response_id_capture_large_body_only_captures_id_within_bounded_prefix() {
    let output = "x".repeat(2 * 1024 * 1024);
    let first = format!(r#"{{"id":"resp_large","output":"{output}"}}"#);
    let last = format!(r#"{{"output":"{output}","id":"resp_large"}}"#);
    assert_eq!(answer(&first, 1024).as_deref(), Some("resp_large"));
    assert_eq!(answer(&last, 1024), None);
}

#[test]
fn sse_response_id_capture_fragmented_response_created_event_captures_response_id() {
    let id = events(&[
        r#"data: {"type":"response.cre"#,
        "ated\",\"response\":{\"id\":\"resp_123\"}}\r",
        "\n\r\ndata: [DONE]\n\n",
    ]);
    assert_eq!(id.as_deref(), Some("resp_123"));
}

#[test]
fn sse_response_id_capture_malformed_event_does_not_discard_later_valid_event() {
    let id = events(&[
        "data: {not-json}\n\n",
        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_valid\"}}\n\n",
    ]);
    assert_eq!(id.as_deref(), Some("resp_valid"));
}

#[test]
fn sse_response_id_capture_malformed_event_after_response_id_does_not_capture_invalid_id() {
    let id = events(&[
        "data: {\"response\":{\"id\":\"resp_invalid\"},not-json}\n\n",
        "data: {\"response\":{\"id\":\"resp_valid\"}}\n\n",
    ]);
    assert_eq!(id.as_deref(), Some("resp_valid"));
}

#[test]
fn sse_response_id_capture_nested_response_id_takes_priority_over_direct_fallback() {
    let id = events(&["data: {\"response\":{\"id\":\"resp_nested\"},\"id\":\"resp_direct\"}\n\n"]);
    assert_eq!(id.as_deref(), Some("resp_nested"));
}

#[test]
fn sse_response_id_capture_oversized_fragmented_response_created_event_captures_response_id() {
    let text = "x".repeat(80 * 1024);
    let event = format!(
        "data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp_oversized\",\"instructions\":\"{text}\"}}}}\n\n"
    );
    let mut capture = EventCapture::default();
    for part in event.as_bytes().chunks(1024) {
        capture.read(part);
    }
    assert_eq!(capture.id(), Some("resp_oversized"));
}

#[test]
fn sse_response_id_capture_stream_with_non_response_events_keeps_first_response_id() {
    let mut capture = EventCapture::default();
    capture.read(b": keep-alive\n\ndata: {\"type\":\"response.output_item.added\",\"id\":\"item_1\",\"item\":{\"id\":\"resp_not_top_level\"}}\n\n");
    assert_eq!(capture.id(), None);
    capture.read(b"data:{\"type\":\"response.completed\",\"id\":\"resp_first\"}\n\ndata: {\"response\":{\"id\":\"resp_second\"}}\n\n");
    capture.read(b"data: {\"response\":{\"id\":\"resp_third\"}}\n\n");
    assert_eq!(capture.id(), Some("resp_first"));
}

#[test]
fn sse_response_id_capture_stream_with_no_response_id_leaves_capture_empty() {
    let id = events(&[
        "data: {\"type\":\"response.output_text.delta\",\"delta\":\"hello\"}\n\ndata: [DONE]\n\n",
    ]);
    assert_eq!(id, None);
}

#[test]
fn sse_response_id_capture_fragmented_oversized_event_resumes_on_next_event() {
    const START: &str = "data: {\"response\":{\"instructions\":\"";
    let start = format!("{START}{}", "x".repeat(64 * 1024 + 1 - START.len()));
    for tail in [
        "\",\"id\":\"resp_too_late\"}}",
        "data: {\"response\":{\"id\":\"resp_in_tail\"}}",
    ] {
        let rest = format!("{tail}\n\ndata: {{\"response\":{{\"id\":\"resp_completed\"}}}}\n\n");
        let id = events(&[&start, &rest]);
        assert_eq!(id.as_deref(), Some("resp_completed"));
    }
}

#[test]
fn sse_response_id_capture_concurrent_streams_remain_isolated() {
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..100)
            .map(|index| {
                scope.spawn(move || {
                    let id = format!("resp_{index}");
                    let event = format!("data: {{\"response\":{{\"id\":\"{id}\"}}}}\n\n");
                    assert_eq!(events(&[&event]), Some(id));
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
    });
}
