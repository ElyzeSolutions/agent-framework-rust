//! Which span is in which one.

use agent_framework_core::types::Message;
use agent_framework_core::{ChatClient, ChatRequest, ChatStream, ClientInfo};
use agent_framework_testkit::FakeClient;
use tracing::{Instrument as _, info_span};

use super::{Probe, SENSITIVE, model, run, test_model};

/// A provider with spans of its own: one while it makes the stream, and one while it works.
struct Provider(FakeClient);

impl ChatClient for Provider {
    fn info(&self) -> &ClientInfo {
        self.0.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        info_span!("sync_setup").in_scope(|| ());
        let next = self.0.clone();
        ChatStream::from_future(async move {
            tokio::task::yield_now().await;
            info_span!("HTTP POST").in_scope(|| ());
            Ok(next.respond(request))
        })
    }
}

#[tokio::test]
async fn test_chat_client_streaming_sync_setup_span_is_parented_to_chat_span() {
    let probe = Probe::new(&[]);
    let request = probe.request(test_model(), true);
    run(Provider(model()), request).await.unwrap();
    assert!(probe.recording.span("sync_setup").is_in(&probe.chat()));
}

#[tokio::test]
async fn test_http_span_nested_under_chat_span() {
    for is_streamed in [false, true] {
        let probe = Probe::new(&[]);
        let request = probe.request(test_model(), is_streamed);
        run(Provider(model()), request).await.unwrap();
        assert!(probe.recording.span("HTTP POST").is_in(&probe.chat()));
    }
}

#[tokio::test]
async fn test_chat_span_nested_under_explicit_outer_span() {
    for is_streamed in [false, true] {
        let probe = Probe::new(&[]);
        let request = probe.request(test_model(), is_streamed);
        let work = run(model(), request).instrument(info_span!("outer"));
        work.await.unwrap();
        let outer = probe.recording.span("outer");
        assert!(probe.chat().is_in(&outer));
    }
}

/// The names of the events in the span of a stream. The reader has a span of its own.
async fn events_of_stream() -> (Vec<&'static str>, usize) {
    let probe = Probe::new(SENSITIVE);
    let messages = vec![Message::user("Test")];
    let request = probe.request_with(messages, test_model(), true);
    let work = run(model(), request).instrument(info_span!("reader"));
    work.await.unwrap();
    let all = probe.recording.messages().len();
    let mine = probe.recording.messages_in(&probe.chat());
    (mine.iter().map(|event| event.name).collect(), all)
}

#[tokio::test]
async fn test_chat_client_streaming_input_events_correlated_to_chat_span() {
    let (events, all) = events_of_stream().await;
    assert_eq!(events.first(), Some(&"gen_ai.user.message"));
    assert_eq!(events.len(), all);
}

#[tokio::test]
async fn test_chat_client_streaming_output_events_correlated_to_chat_span() {
    let (events, all) = events_of_stream().await;
    assert_eq!(events.last(), Some(&"gen_ai.choice"));
    assert_eq!(events.len(), all);
}
