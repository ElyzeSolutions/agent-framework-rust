//! Streams that come in odd pieces, that break, or that nobody reads to the end.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;

use agent_framework_aws::Frame;
use agent_framework_bedrock::response::{AnswerContext, Interrupted, ServiceError, read_events};
use agent_framework_core::types::{ChatResponse, ErrorKind, FinishReason, Result, UsageDetails};
use agent_framework_core::{ChatClient as _, ChatStream, Delivery};
use agent_framework_testkit::check_no_local_call;
use agent_framework_transport::{Body, TransportError, TransportErrorKind};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use http::HeaderMap;
use serde_json::{Value, json};

use crate::service::{Service, body_of, client_of, hello, in_time, ok};

fn events() -> Vec<Value> {
    vec![
        json!({"messageStart": {"role": "assistant"}}),
        json!({"contentBlockDelta": {"delta": {"text": "Grüezi"}, "contentBlockIndex": 0}}),
        json!({"contentBlockStop": {"contentBlockIndex": 0}}),
        json!({"contentBlockStart": {
            "start": {"toolUse": {"toolUseId": "c1", "name": "a"}},
            "contentBlockIndex": 1,
        }}),
        json!({"contentBlockDelta": {"delta": {"toolUse": {"input": "{}"}}, "contentBlockIndex": 1}}),
        json!({"contentBlockStop": {"contentBlockIndex": 1}}),
        json!({"messageStop": {"stopReason": "tool_use"}}),
        json!({"metadata": {"usage": {"inputTokens": 1, "outputTokens": 2, "totalTokens": 3}}}),
    ]
}

fn context() -> AnswerContext {
    let id = (
        "x-amzn-requestid".parse().unwrap(),
        "req-1".parse().unwrap(),
    );
    AnswerContext::new("test-model", &HeaderMap::from_iter([id]))
}

fn read(body: Body) -> ChatStream {
    read_events(body, context())
}

async fn finish(body: Body) -> Result<ChatResponse> {
    in_time(read(body).finish()).await
}

fn pieces(bytes: &[u8], size: usize) -> Body {
    let parts: Vec<_> = bytes.chunks(size).map(Bytes::copy_from_slice).collect();
    Body::stream(stream::iter(parts.into_iter().map(Ok)))
}

fn check(response: &ChatResponse) {
    assert_eq!(response.text(), "Grüezi");
    assert_eq!(response.response_id.as_deref(), Some("req-1"));
    assert_eq!(response.finish_reason, Some(FinishReason::TOOL_CALLS));
    let contents = response.messages[0].contents.iter();
    let calls: Vec<_> = contents.filter_map(|it| it.as_function_call()).collect();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].call_id, "c1");
}

#[tokio::test]
async fn the_answer_is_the_same_for_each_cut_of_the_body() {
    let bytes = body_of(&events());
    for size in [1, 2, 3, 7, 64, bytes.len()] {
        let response = finish(pieces(&bytes, size)).await.unwrap();
        check(&response);
        let usage = response.usage_details.unwrap();
        assert_eq!(usage.get(UsageDetails::TOTAL), Some(3));
    }
}

/// A connection can close at any byte. An answer without its end must never look complete.
#[tokio::test]
async fn a_body_that_ends_too_early_is_an_error() {
    let all = events();
    let bytes = body_of(&all);
    let message = body_of(&all[..all.len() - 1]).len();
    for end in 0..bytes.len() {
        let result = finish(Body::full(bytes[..end].to_vec())).await;
        if end == message {
            // Only the cost is missing.
            let response = result.unwrap();
            check(&response);
            assert_eq!(response.usage_details, None);
            continue;
        }
        let error = result.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClient, "{end}");
        let detail = error.detail::<Interrupted>().unwrap();
        assert_eq!(detail.request_id.as_deref(), Some("req-1"));
        assert!(detail.events < all.len());
    }
}

#[tokio::test]
async fn a_connection_that_breaks_is_the_cause_of_the_error() {
    let start = body_of(&events()[..2]);
    let broken = TransportError::new(TransportErrorKind::Other, "the line is gone");
    let body = Body::stream(stream::iter([Ok(start.into()), Err(broken)]));
    let mut stream = read(body);
    let first = in_time(stream.next()).await.unwrap().unwrap();
    assert_eq!(first.text(), "Grüezi");
    let error = in_time(stream.next()).await.unwrap().unwrap_err();
    assert_eq!(error.detail::<Interrupted>().unwrap().events, 2);
    assert!(error.downcast_ref::<TransportError>().is_some());
}

#[tokio::test]
async fn an_error_of_the_service_inside_of_a_stream_ends_it() {
    let failure = Frame::new(
        [
            (":message-type", "exception"),
            (":exception-type", "throttlingException"),
        ],
        json!({"message": "Too many tokens"}).to_string(),
    );
    let mut bytes = body_of(&events()[..2]);
    bytes.extend(failure.to_bytes().unwrap());
    bytes.extend(body_of(&events()[2..]));
    let error = finish(Body::full(bytes)).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    let cause = error.downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.code.as_deref(), Some("throttlingException"));
    assert_eq!(cause.message.as_deref(), Some("Too many tokens"));
    assert_eq!(error.detail::<Interrupted>().unwrap().events, 2);
}

#[tokio::test]
async fn an_event_that_makes_no_sense_is_an_error() {
    let delta =
        |delta: Value| json!({"contentBlockDelta": {"delta": delta, "contentBlockIndex": 4}});
    let wrong = [
        body_of(&[delta(json!({"toolUse": {"input": "{}"}}))]),
        body_of(&[delta(json!({"reasoningContent": {"redactedContent": "?"}}))]),
        body_of(&[json!({"contentBlockStart": {"start": {"toolUse": {"toolUseId": "c"}}}})]),
        b"<html>This is the page of a gateway</html>".repeat(4),
    ];
    for bytes in wrong {
        let error = finish(Body::full(bytes)).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidResponse);
        assert!(error.detail::<Interrupted>().is_some());
    }
}

/// A new event or a new kind of block does not break an older client.
#[tokio::test]
async fn an_unknown_event_is_left_out() {
    let mut all = events();
    all.insert(1, json!({"somethingNew": {"a": 1}}));
    all.insert(
        2,
        json!({"contentBlockDelta": {"delta": {"new": 1}, "contentBlockIndex": 9}}),
    );
    all.insert(3, json!({"metadata": {"trace": {}}}));
    check(&finish(Body::full(body_of(&all))).await.unwrap());
}

/// After the last event nobody waits for the end of the connection.
#[tokio::test]
async fn an_answer_ends_with_its_last_event() {
    let bytes = Bytes::from(body_of(&events()));
    let body = stream::iter([Ok(bytes)]).chain(stream::pending());
    check(&finish(Body::stream(body)).await.unwrap());
}

/// Tells when the body goes away.
struct Closed(Arc<AtomicBool>);

impl Drop for Closed {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A service that begins and then stays silent.
fn silent() -> (Service, Arc<AtomicBool>) {
    let closed = Arc::new(AtomicBool::new(false));
    let mark = Arc::clone(&closed);
    let service = Service::new(move |_| {
        let mark = Closed(Arc::clone(&mark));
        let mut first = Some(Bytes::from(body_of(&events()[..2])));
        let body = stream::poll_fn(move |_| {
            let _ = &mark;
            first
                .take()
                .map_or(Poll::Pending, |it| Poll::Ready(Some(Ok(it))))
        });
        let mut answer = ok("");
        answer.body = Body::stream(body);
        answer
    });
    (service, closed)
}

#[tokio::test]
async fn a_dropped_stream_closes_the_connection() {
    let (service, closed) = silent();
    let request = hello().with_delivery(Delivery::Streamed);
    let mut stream = client_of(&service, "test-model").respond(request);
    assert!(in_time(stream.next()).await.unwrap().is_ok());
    assert!(!closed.load(Ordering::Relaxed));
    drop(stream);
    assert!(closed.load(Ordering::Relaxed));
}

#[tokio::test]
async fn a_stopped_run_closes_the_connection() {
    let (service, closed) = silent();
    let request = hello().with_delivery(Delivery::Streamed);
    let stop = request.call.stop.clone();
    let mut stream = client_of(&service, "test-model").respond(request);
    assert!(in_time(stream.next()).await.unwrap().is_ok());
    stop.stop("closed");
    let error = in_time(stream.next()).await.unwrap().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert!(closed.load(Ordering::Relaxed));
}

/// The time grows with the length and not with its square.
#[tokio::test]
async fn a_very_long_stream_is_read_fast() {
    let word = json!({"contentBlockDelta": {"delta": {"text": "word."}, "contentBlockIndex": 0}});
    let mut all = vec![word; 50_000];
    all.push(json!({"messageStop": {"stopReason": "end_turn"}}));
    let response = finish(pieces(&body_of(&all), 1000)).await.unwrap();
    assert_eq!(response.text().len(), 250_000);
}

#[tokio::test]
async fn guardrail_stops_local_calls() {
    let mut input = events();
    input[6] = json!({"messageStop":{"stopReason":"guardrail_intervened"}});
    if let Ok(answer) = finish(pieces(&body_of(&input), 64)).await {
        assert_eq!(answer.finish_reason, Some(FinishReason::CONTENT_FILTER));
        for content in answer.messages.iter().flat_map(|m| &m.contents) {
            if let Some(call) = content.as_function_call() {
                assert!(call.informational_only, "blocked call is executable");
            }
        }
    }
}

/// The reasons that say that the answer is not what the model wanted to say, and a reason that nobody knows.
const NOT_CONFIRMED: [&str; 6] = [
    "guardrail_intervened",
    "content_filtered",
    "max_tokens",
    "model_context_window_exceeded",
    "malformed_tool_use",
    "something_new",
];

#[tokio::test]
async fn only_a_reason_that_fits_confirms_a_call() {
    for reason in NOT_CONFIRMED {
        let mut input = events();
        input[6] = json!({"messageStop": {"stopReason": reason}});
        let stream = read(pieces(&body_of(&input), 64));
        in_time(check_no_local_call(stream)).await.unwrap_err();
        let content = json!([{"toolUse": {"toolUseId": "c1", "name": "a", "input": {}}}]);
        let message = json!({"role": "assistant", "content": content});
        let whole = json!({"output": {"message": message}, "stopReason": reason});
        let client = client_of(&Service::json(whole), "test-model");
        let request = hello().with_delivery(Delivery::Whole);
        in_time(check_no_local_call(client.respond(request)))
            .await
            .unwrap_err();
    }
    // Without a call, the text of the answer is worth something.
    let mut input = events();
    input.drain(3..6);
    input[3] = json!({"messageStop": {"stopReason": "guardrail_intervened"}});
    let response = finish(pieces(&body_of(&input), 64)).await.unwrap();
    assert_eq!(response.finish_reason, Some(FinishReason::CONTENT_FILTER));
    assert_eq!(response.text(), "Grüezi");
}
