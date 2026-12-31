//! The connection of a stream closes in each case.
//!
//! Python has a hook that changes each update. Here a program stops to read, and that is what a failed hook does too.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::telemetry::{FreshProcess, features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{ChatClient as _, ChatOptions, ChatStream, StopToken};
use agent_framework_openai::completions::OpenAiChatCompletionClient;
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use bytes::Bytes;
use futures_util::{StreamExt as _, stream};
use http::{HeaderMap, StatusCode};
use serde_json::json;

use crate::completions::{builder, client_of, delta, events};
use crate::requests::{Service, hello, run};

/// Knows when the body is gone.
#[derive(Clone, Default)]
struct Watched {
    closed: Arc<AtomicBool>,
    /// More pieces come, but not now.
    waits: bool,
}

struct OnDrop(Arc<AtomicBool>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Watched {
    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    fn client(&self) -> OpenAiChatCompletionClient {
        let builder = builder().model("test-model").transport(self.clone());
        builder.build().unwrap()
    }
}

impl Transport for Watched {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let guard = OnDrop(Arc::clone(&self.closed));
        let text = |text: &str| delta(json!({"role": "assistant", "content": text}));
        let (start, end) = (text("hello"), text("world"));
        let first = Bytes::from(format!("data: {start}\n\n"));
        let last = Bytes::from(events(&[end]));
        let waits = self.waits;
        let parts = stream::iter([first, last]).then(move |part| {
            let _ = &guard;
            let is_last = part.ends_with(b"[DONE]\n\n");
            async move {
                if waits && is_last {
                    std::future::pending::<()>().await;
                }
                Ok(part)
            }
        });
        let body = Body::stream(parts.boxed());
        let answer = TransportResponse::new(StatusCode::OK, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

async fn first(stream: &mut ChatStream) {
    let update = stream.next().await.unwrap().unwrap();
    assert_eq!(update.text(), "hello");
}

fn ask(client: &OpenAiChatCompletionClient) -> ChatStream {
    client.respond(hello(ChatOptions::default()))
}

#[test]
fn test_streaming_closes_provider_stream_when_consumer_stops_early() {
    let service = Watched::default();
    run(async {
        let mut stream = ask(&service.client());
        first(&mut stream).await;
        assert!(!service.is_closed());
        drop(stream);
    });
    assert!(service.is_closed());
}

#[test]
fn test_streaming_closes_provider_stream_when_transform_hook_raises() {
    let service = Watched::default();
    run(async {
        let stream = ask(&service.client());
        let failed = stream.map(|_| Err::<(), _>("hook blew up"));
        let mut failed = std::pin::pin!(futures_util::TryStreamExt::try_collect::<Vec<_>>(failed));
        assert_eq!(failed.as_mut().await, Err("hook blew up"));
        // The program lets go of the stream when it ends this block.
    });
    assert!(service.is_closed());
}

#[test]
fn test_streaming_closes_provider_stream_on_cancellation() {
    let service = Watched {
        waits: true,
        ..Watched::default()
    };
    run(async {
        let stop = StopToken::new();
        let mut request = hello(ChatOptions::default());
        request.call.stop = stop.clone();
        let mut stream = service.client().respond(request);
        first(&mut stream).await;
        stop.stop("the person left");
        assert!(stream.next().await.unwrap().is_err());
        assert!(service.is_closed());
    });
}

#[test]
fn test_streaming_closes_provider_stream_on_completion() {
    let service = Watched::default();
    run(async {
        let mut stream = ask(&service.client());
        while let Some(update) = stream.next().await {
            update.unwrap();
        }
        assert!(service.is_closed());
        assert_eq!(stream.finish().await.unwrap().text(), "helloworld");
    });
}

#[test]
fn test_streaming_feature_is_marked_when_request_is_sent() {
    let process = FreshProcess::start();
    let service = Service::with_text(StatusCode::OK, events(&[]));
    let client = client_of(&service);
    let stream = client.respond(hello(ChatOptions::default()));
    assert_eq!(process.token(), None);
    mark_feature_used(features::AGENT);
    // A stream without a reason for its end is an error here. The request went out, and only that counts.
    let _ = run(stream.finish());
    let expected = format!("v1.{:x}", 1_u128 << 56 | 1);
    assert_eq!(process.token(), Some(expected));
}
