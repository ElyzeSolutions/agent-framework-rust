//! The form of the stream.

use std::time::Duration;

use agent_framework_ag_ui::{AgUiAgent, EndpointBuilder};
use agent_framework_core::types::{Error, ErrorKind};
use tokio::time::sleep;

use crate::support::*;

fn simple() -> AgUiAgent {
    AgUiAgent::new(Stub::new(&updates(&[said("Hi")])))
}

/// The model says nothing for a while.
fn slow() -> AgUiAgent {
    AgUiAgent::new(Acting::new(|_, out| async move {
        sleep(Duration::from_millis(50)).await;
        out.send(agent_update(&json!({"contents": said("Done")})))
            .await;
        Ok(())
    }))
}

fn is_stream(answer: &Answered) {
    assert_eq!(answer.status, 200);
    assert_eq!(
        answer.header("content-type"),
        "text/event-stream; charset=utf-8"
    );
    assert_eq!(answer.header("cache-control"), "no-cache");
    assert_eq!(answer.header("connection"), "keep-alive");
    assert_eq!(answer.header("x-accel-buffering"), "no");
    assert!(!answer.text.contains("data: data:"));
    in_order(
        &answer.events(),
        &["RUN_STARTED", "TEXT_MESSAGE_CONTENT", "RUN_FINISHED"],
    );
}

#[tokio::test(start_paused = true)]
async fn test_endpoint_keepalive_enabled_emits_static_comment_during_silent_gap() {
    let every = Duration::from_millis(10);
    let endpoint = open_to(slow(), SCOPE)
        .keepalive(Some(every))
        .build()
        .unwrap();
    let answer = send(&endpoint, &user("Hello")).await;
    is_stream(&answer);
    let comments: Vec<_> = answer
        .text
        .lines()
        .filter(|line| line.starts_with(':'))
        .collect();
    assert_eq!(comments, [": keepalive"; 4]);
}

#[tokio::test(start_paused = true)]
async fn test_endpoint_keepalive_disabled_preserves_streaming_response_shape() {
    let endpoint = open_to(slow(), SCOPE).keepalive(None).build().unwrap();
    let answer = send(&endpoint, &user("Hello")).await;
    is_stream(&answer);
    assert!(!answer.text.contains(": keepalive"));
}

#[tokio::test(start_paused = true)]
async fn test_add_endpoint_keepalive_default_is_enabled() {
    let agent = AgUiAgent::new(Acting::new(|_, _| async {
        sleep(Duration::from_secs(16)).await;
        Ok(())
    }));
    let answer = send(&endpoint(agent), &user("Hello")).await;
    assert_eq!(answer.text.matches(": keepalive\n\n").count(), 1);
}

fn refused(builder: EndpointBuilder, text: &str) {
    let error = builder.build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert!(error.message().contains(text), "{error}");
}

#[test]
fn test_add_endpoint_rejects_non_positive_keepalive_interval() {
    let wrong = open_to(simple(), SCOPE).keepalive(Some(Duration::ZERO));
    refused(wrong, "keepalive_seconds must be positive");
}

#[test]
fn test_add_endpoint_rejects_invalid_detached_run_limits() {
    let none = open_to(simple(), SCOPE).max_detached(0);
    refused(none, "max_detached_runs must be greater than 0");
    let short = open_to(simple(), SCOPE).detached_timeout(Duration::ZERO);
    refused(short, "detached_run_timeout_seconds must be positive");
}

#[tokio::test]
async fn test_endpoint_streaming_error_emits_run_error_event() {
    let source = Playing::new(|input, out| async move {
        out.send(bookend("RUN_STARTED", &input)).await;
        Err(Error::new(ErrorKind::Other, "stream exploded"))
    });
    let input = json!({"runId": "run-1", "threadId": "thread-1", "messages": [{"role": "user", "content": "Hello"}]});
    let answer = send(&endpoint(source), &input).await;
    let events = answer.events();
    exactly(&events, &["RUN_STARTED", "RUN_ERROR"]);
    assert_eq!(events[1]["code"], "Other");
    assert!(!answer.text.contains("exploded"));
}
