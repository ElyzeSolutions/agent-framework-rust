//! Each way in which an answer ends. Only an answer that the service ended is complete.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

use agent_framework_core::types::{ErrorKind, FinishReason, OperationState, UsageDetails};
use agent_framework_openai::response::{AnswerFacts, Interrupted, ServiceError, read_events};
use agent_framework_transport::{Body, TransportError, TransportErrorKind};
use bytes::Bytes;
use futures_util::{FutureExt as _, StreamExt as _, stream};
use serde_json::{Value, json};

use crate::answers::{Read, body, context, delta, read_parts, read_stream, run, with};

fn created(id: &str) -> Value {
    json!({"type": "response.created", "response": {"id": id, "status": "in_progress"}})
}

fn ended(status: &str) -> Value {
    let usage = json!({"input_tokens": 3, "output_tokens": 4, "total_tokens": 7});
    let answer = with(json!({"id": "resp_1", "status": status, "usage": usage}));
    json!({"type": format!("response.{status}"), "response": answer})
}

fn broken() -> TransportError {
    TransportError::new(TransportErrorKind::Interrupted, "the connection was reset")
}

/// Reads this body, and then an error of the connection.
fn then_broken(body: String) -> Read {
    let parts = [Ok(Bytes::from(body)), Err(broken())];
    read_parts(Body::stream(stream::iter(parts)), context())
}

fn check_interrupted(read: &Read, response_id: Option<&str>, events: usize) {
    let error = read.error();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    let text = error.to_string();
    assert!(text.contains("the answer was cut before its end"), "{text}");
    let detail: &Interrupted = error.detail().unwrap();
    assert_eq!(detail.response_id.as_deref(), response_id);
    assert_eq!(detail.events, events);
    assert_eq!(read.updates.len(), events);
}

#[test]
fn a_broken_connection_is_an_error_that_says_so() {
    let text = delta("output_text", "msg_1", "The amount is 12");
    let read = then_broken(body(&[created("resp_1"), text]));
    check_interrupted(&read, Some("resp_1"), 2);
    let cause: &TransportError = read.error().downcast_ref().unwrap();
    assert_eq!(cause.kind(), TransportErrorKind::Interrupted);
    assert!(
        read.error()
            .to_string()
            .contains("the connection was reset")
    );
}

#[test]
fn a_body_that_ends_too_early_is_never_a_complete_answer() {
    let events = body(&[created("resp_1"), delta("output_text", "msg_1", "12")]);
    let half = r#"data: {"type":"response.completed","respo"#;
    for end in ["", "data: [DONE]\n\n", half] {
        let read = read_stream(format!("{events}{end}"), context());
        check_interrupted(&read, Some("resp_1"), 2);
    }
}

#[test]
fn a_resumed_answer_is_known_before_its_first_event() {
    check_interrupted(&read_stream("", context()), None, 0);
    let mut context = context();
    context.continues = Some("resp_7".into());
    check_interrupted(&read_stream("", context), Some("resp_7"), 0);
}

#[test]
fn usage_is_known_for_each_way_an_answer_ends() {
    for (status, reason) in [
        ("completed", Some(FinishReason::STOP)),
        ("incomplete", None),
        ("failed", None),
        ("cancelled", None),
    ] {
        let read = read_stream(body(&[created("resp_1"), ended(status)]), context());
        let answer = read.answer();
        let usage = answer.usage_details.as_ref().unwrap();
        assert_eq!(usage.get(UsageDetails::TOTAL), Some(7), "{status}");
        assert_eq!(answer.finish_reason, reason);
        assert_eq!(answer.operation_state, Some(OperationState::Terminal));
        assert_eq!(answer.continuation_token, None);
        let facts = AnswerFacts::of(&answer.raw).unwrap();
        assert_eq!(facts.status.as_deref(), Some(status));
    }
}

/// A state is no error, but a caller can find out why.
#[test]
fn a_failed_answer_says_why() {
    let mut end = ended("failed");
    end["response"]["error"] = json!({"code": "server_error", "message": "Out of memory."});
    let mut context = context();
    let id = http::HeaderValue::from_static("req_1");
    context.headers.insert("x-request-id", id);
    let read = read_stream(body(&[created("resp_1"), end]), context);
    let facts = AnswerFacts::of(&read.answer().raw).unwrap();
    assert_eq!(facts.request_id(), Some("req_1"));
    let error = facts.error.as_ref().unwrap();
    assert_eq!(error.code.as_deref(), Some("server_error"));
    assert_eq!(error.message.as_deref(), Some("Out of memory."));
}

#[test]
fn an_incomplete_answer_says_why() {
    let mut end = ended("incomplete");
    end["response"]["incomplete_details"] = json!({"reason": "max_tool_calls"});
    let read = read_stream(body(&[end]), context());
    let facts = AnswerFacts::of(&read.answer().raw).unwrap();
    assert_eq!(facts.incomplete_reason.as_deref(), Some("max_tool_calls"));
}

/// The service documents flat fields, and some services send them inside of `error`.
#[test]
fn an_error_event_has_two_forms() {
    let details = json!({"code": "rate_limit_exceeded", "message": "Slow down.", "param": null});
    let mut flat = details.clone();
    flat["type"] = json!("error");
    let nested = json!({"type": "error", "error": details});
    let without_type = json!({"error": details});
    for event in [flat, nested, without_type] {
        let text = delta("output_text", "msg_1", "12");
        let read = read_stream(body(&[created("resp_1"), text, event]), context());
        assert_eq!(read.updates.len(), 2);
        let cause: &ServiceError = read.error().downcast_ref().unwrap();
        assert_eq!(cause.code.as_deref(), Some("rate_limit_exceeded"));
        assert_eq!(cause.message.as_deref(), Some("Slow down."));
        assert_eq!(cause.status, None);
    }
}

#[test]
fn an_error_event_without_details_is_still_an_error() {
    let read = read_stream("event: error\ndata: {}\n\n", context());
    assert_eq!(read.updates.len(), 0);
    assert!(read.error().downcast_ref::<ServiceError>().is_some());
}

#[test]
fn an_event_that_is_no_json_is_an_error() {
    let events = body(&[created("resp_1")]);
    let read = read_stream(format!("{events}data: <html>\n\n"), context());
    assert_eq!(read.updates.len(), 1);
    assert_eq!(read.error().kind(), ErrorKind::ChatClientInvalidResponse);
}

#[test]
fn nothing_after_the_end_changes_the_answer() {
    let events = body(&[delta("output_text", "msg_1", "12"), ended("completed")]);
    let read = then_broken(events.clone());
    assert_eq!(read.answer().text(), "12");

    let more = body(&[delta("output_text", "msg_1", "34")]);
    let read = read_stream(format!("{events}{more}"), context());
    assert_eq!(read.updates.len(), 2);
    assert_eq!(read.answer().text(), "12");
}

/// Some services keep the connection open after the last event.
#[test]
fn the_answer_does_not_wait_for_the_end_of_the_body() {
    let events = Bytes::from(body(&[ended("completed")]));
    let parts = stream::iter([Ok(events)]).chain(stream::pending());
    let read = read_parts(Body::stream(parts), context());
    assert_eq!(read.answer().finish_reason, Some(FinishReason::STOP));
}

#[test]
fn an_answer_that_ended_before_its_first_event_still_needs_an_orderly_end() {
    let mut created = created("resp_1");
    created["response"]["status"] = json!("completed");
    let events = body(&[created, delta("output_text", "msg_1", "12")]);
    assert_eq!(read_stream(events.clone(), context()).answer().text(), "12");
    check_interrupted(&then_broken(events), Some("resp_1"), 2);
}

/// The first event can have the whole answer, for example when a caller asks for an old one.
#[test]
fn the_first_event_can_have_the_usage() {
    let mut only = ended("incomplete");
    only["type"] = json!("response.created");
    only["response"]["incomplete_details"] = json!({"reason": "max_output_tokens"});
    let end = ended("completed");
    for (events, expected) in [
        (vec![only.clone()], FinishReason::LENGTH),
        (vec![only, end], FinishReason::STOP),
    ] {
        let read = read_stream(body(&events), context());
        let answer = read.answer();
        let usage = answer.usage_details.as_ref().unwrap();
        assert_eq!(usage.get(UsageDetails::TOTAL), Some(7));
        assert_eq!(answer.finish_reason, Some(expected));
        assert!(answer.created_at.is_some());
    }
}

#[test]
fn a_reader_gets_each_text_before_the_next_part_arrives() {
    let first = body(&[created("resp_1"), delta("output_text", "msg_1", "12")]);
    let parts = stream::iter([Ok(Bytes::from(first))]).chain(stream::pending());
    let mut answer = read_events(Body::stream(parts), context());
    let next = || answer.next().now_or_never();
    let mut next = next;
    assert!(matches!(next(), Some(Some(Ok(_)))));
    let Some(Some(Ok(update))) = next() else {
        panic!("the text waits for the next part")
    };
    assert_eq!(update.text(), "12");
    assert!(next().is_none(), "the next part is not here");
}

#[test]
fn a_dropped_stream_drops_the_body() {
    struct Mark(Arc<AtomicBool>);
    impl Drop for Mark {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let is_dropped = Arc::new(AtomicBool::new(false));
    let mark = Mark(Arc::clone(&is_dropped));
    let mut first = Some(Bytes::from(body(&[created("resp_1")])));
    let parts = stream::poll_fn(move |_| {
        let _open = &mark;
        first
            .take()
            .map_or(Poll::Pending, |part| Poll::Ready(Some(Ok(part))))
    });
    let mut answer = read_events(Body::stream(parts), context());
    run(async { answer.next().await.unwrap().unwrap() });
    assert!(!is_dropped.load(Ordering::Relaxed));
    drop(answer);
    assert!(is_dropped.load(Ordering::Relaxed));
}

#[test]
#[ignore = "finding 9"]
fn review_result_without_item_id_appears_once() {
    use crate::answers::{added, done};
    let result = json!({"type":"function_call_output","call_id":"c","output":"paid"});
    let read = crate::answers::stream(&[added(&result), done(&result)]);
    assert_eq!(read.contents().len(), 1);
}

#[test]
#[ignore = "finding 4"]
fn review_unknown_output_keeps_its_place() {
    let message = |text: &str| {
        json!({"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":text}]})
    };
    let contents = crate::answers::contents(json!([
        message("before"), {"type":"future_action","id":"a","value":17}, message("after")
    ]));
    assert_eq!(contents.len(), 3);
    assert_eq!(serde_json::to_value(&contents[1]).unwrap()["value"], 17);
}

#[test]
#[ignore = "finding 10"]
fn review_answer_debug_omits_cookies() {
    let mut facts = AnswerFacts::default();
    facts.headers.insert(
        http::header::SET_COOKIE,
        http::HeaderValue::from_static("session=private-value"),
    );
    assert!(!format!("{facts:?}").contains("private-value"));
}

#[test]
#[ignore = "finding 14"]
fn review_empty_chunk_inside_crlf_keeps_multiline_event() {
    let parts = [
        Ok(Bytes::from_static(
            b"data: {\"type\":\"response.completed\",\r",
        )),
        Ok(Bytes::new()),
        Ok(Bytes::from_static(
            b"\ndata: \"response\":{\"status\":\"completed\"}}\r\n\r\n",
        )),
    ];
    let read = read_parts(Body::stream(stream::iter(parts)), context());
    read.end.unwrap();
}
