//! Requests that fail, in each way.

use agent_framework_core::telemetry::metrics::OPERATION_DURATION;
use agent_framework_core::telemetry::{Amount, names};
use agent_framework_core::types::{ChatResponseUpdate, Error, ErrorKind};
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};
use agent_framework_testkit::Reply;

use super::{Probe, SENSITIVE, client, model, run, said, test_model};

const SECRET: &str = "founder-secret-token";

fn failure() -> Error {
    Error::new(ErrorKind::InvalidValue, format!("Test error: {SECRET}"))
}

/// A client that makes its stream with a function.
struct Custom<F>(ClientInfo, F);

impl<F: Fn(ChatRequest) -> ChatStream + Send + Sync> ChatClient for Custom<F> {
    fn info(&self) -> &ClientInfo {
        &self.0
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        (self.1)(request)
    }
}

fn custom<F: Fn(ChatRequest) -> ChatStream + Send + Sync>(make: F) -> Custom<F> {
    Custom(ClientInfo::default(), make)
}

/// Runs a request that fails, and checks its one measurement.
async fn measures(client: impl ChatClient + 'static, is_streamed: bool, kind: &str) {
    let probe = Probe::new(&[]);
    let request = probe.request(test_model(), is_streamed);
    run(client, request).await.unwrap_err();
    let measured = probe.recording.measured(&OPERATION_DURATION);
    assert_eq!(measured.len(), 1);
    assert!(matches!(measured[0].amount, Amount::Seconds(seconds) if seconds >= 0.0));
    let get = |name| measured[0].get(name);
    assert_eq!(get(names::ERROR_TYPE), Some(kind));
    assert_eq!(get(names::REQUEST_MODEL), Some("Test"));
    assert_eq!(get(names::OPERATION), Some("chat"));
    assert!(probe.chat().is_error());
}

#[tokio::test]
async fn test_chat_client_observability_exception() {
    for (switches, is_sensitive) in [(SENSITIVE, true), (&[], false)] {
        let probe = Probe::new(switches);
        let request = probe.request(test_model(), false);
        let error = run(client(failure()), request).await.unwrap_err();
        assert!(error.to_string().contains("Test error"));
        let span = probe.chat();
        assert!(span.is_error());
        let kind = span.get(names::ERROR_TYPE);
        assert_eq!(kind.as_deref(), Some("InvalidValue"));
        let description = span.get("otel.status_description");
        assert_eq!(description.is_some(), is_sensitive);
        let lines = probe.recording.lines();
        let exception = lines.iter().find(|line| line.message == "exception");
        assert_eq!(exception.is_some(), is_sensitive);
        assert!(exception.is_none_or(|line| line.is_in(&span)));
        assert_eq!(probe.recording.everything().contains(SECRET), is_sensitive);
    }
}

#[tokio::test]
async fn test_chat_client_streaming_observability_exception() {
    let probe = Probe::new(SENSITIVE);
    let reply = Reply::Broken(vec![said("Hello")], failure());
    let request = probe.request(test_model(), true);
    run(client(reply), request).await.unwrap_err();
    assert!(probe.chat().is_error());
}

#[tokio::test]
async fn test_capture_exception() {
    let probe = Probe::new(SENSITIVE);
    let span = tracing::info_span!(
        "test_span",
        error.type = tracing::field::Empty,
        otel.status_code = tracing::field::Empty,
        otel.status_description = tracing::field::Empty,
    );
    probe
        .telemetry
        .fail(&span, "InvalidValue", &failure().to_string());
    drop(span);
    let span = probe.recording.span("test_span");
    assert!(span.is_error());
    let kind = span.get(names::ERROR_TYPE);
    assert_eq!(kind.as_deref(), Some("InvalidValue"));
    let description = span.get("otel.status_description").unwrap();
    assert!(description.contains(SECRET));
    let lines = probe.recording.lines();
    let exception = lines.iter().find(|line| line.message == "exception");
    assert!(format!("{:?}", exception.unwrap()).contains(SECRET));
}

#[tokio::test]
async fn test_chat_client_records_duration_on_error() {
    measures(client(failure()), false, "InvalidValue").await;
}

#[tokio::test]
async fn test_chat_client_records_duration_on_streaming_error() {
    let error = Error::new(ErrorKind::ChatClient, "stream broke");
    let reply = Reply::Broken(vec![said("Hello")], error);
    measures(client(reply), true, "ChatClient").await;
}

#[tokio::test]
async fn test_chat_client_records_duration_when_stream_setup_fails() {
    let broken = custom(|_| ChatStream::from_error(failure()));
    measures(broken, true, "InvalidValue").await;
}

#[tokio::test]
async fn test_chat_client_records_duration_when_stream_finalizer_fails() {
    let broken = custom(|_| {
        let updates: [Result<ChatResponseUpdate, Error>; 1] = [Ok(said("Hello"))];
        let updates = futures_util::stream::iter(updates);
        ChatStream::from_updates(updates, |_| Err(failure()))
    });
    measures(broken, true, "InvalidValue").await;
}

/// In Rust a step after the answer is a layer. One inside the telemetry belongs to the request.
#[tokio::test]
async fn test_chat_client_records_duration_when_stream_result_hook_fails() {
    let broken = custom(|request| {
        let stream = model().respond(request);
        stream.map_response(|_| Err(failure()))
    });
    measures(broken, true, "InvalidValue").await;
}

#[tokio::test]
async fn test_chat_streaming_super_failure_closes_span() {
    let probe = Probe::new(SENSITIVE);
    let broken = custom(|_| ChatStream::from_error(failure()));
    let request = probe.request(test_model(), true);
    run(broken, request).await.unwrap_err();
    assert!(probe.chat().is_error());
}
