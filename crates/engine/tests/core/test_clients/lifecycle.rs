//! The end of a client.
//!
//! A Python program closes a client with `async with`. In Rust the last owner drops it, and that is the end of what it holds. `close` is
//! for a program that wants to wait for the end and to hear of a failure.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Delivery};
use agent_framework_testkit::{FakeClient, Play, in_time, options, say};
use futures_util::StreamExt as _;
use tokio::sync::Notify;

/// A client that counts how often its connection ends.
struct Connected {
    client: FakeClient,
    ends: Arc<AtomicU32>,
}

impl Connected {
    fn new(client: FakeClient) -> (Self, Arc<AtomicU32>) {
        let ends = Arc::new(AtomicU32::new(0));
        let connected = Self {
            client,
            ends: Arc::clone(&ends),
        };
        (connected, ends)
    }
}

impl Drop for Connected {
    fn drop(&mut self) {
        self.ends.fetch_add(1, Ordering::SeqCst);
    }
}

impl ChatClient for Connected {
    fn info(&self) -> &ClientInfo {
        self.client.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.client.respond(request)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        let error = Error::new(ErrorKind::ChatClient, "close failed");
        Box::pin(std::future::ready(Err(error)))
    }
}

fn count(ends: &AtomicU32) -> u32 {
    ends.load(Ordering::SeqCst)
}

#[tokio::test]
async fn test_base_client_default_lifecycle() {
    let client = FakeClient::default();
    client.close().await.unwrap();
    for (is_streamed, text) in [(false, "Hello"), (true, "Again")] {
        let play = Play::new(&client, options(&[]));
        let play = play.messages(vec![Message::user(text)]);
        let played = play.run(is_streamed).await;
        assert_eq!(played.response().text(), format!("test response - {text}"));
        assert_eq!(played.updates.is_empty(), !is_streamed);
        client.close().await.unwrap();
    }
}

#[tokio::test]
async fn test_base_client_context_calls_close() {
    let failure = Error::new(ErrorKind::ChatClient, "body failed");
    for (fake, is_good) in [
        (FakeClient::new([say("ok")]), true),
        (FakeClient::new([failure]), false),
    ] {
        let (client, ends) = Connected::new(fake);
        let stream = Play::with_client(client, options(&[])).open(Delivery::Whole);
        assert_eq!(count(&ends), 0);
        let end = in_time(stream.unwrap().finish()).await;
        assert_eq!(end.is_ok(), is_good);
        assert_eq!(count(&ends), 1);
    }
}

#[tokio::test]
async fn test_base_client_context_closes_on_cancellation() {
    let (client, ends) = Connected::new(FakeClient::default());
    let entered = Arc::new(Notify::new());
    let signal = Arc::clone(&entered);
    let task = tokio::spawn(async move {
        let _client = client;
        signal.notify_one();
        std::future::pending::<()>().await;
    });
    in_time(entered.notified()).await;
    assert_eq!(count(&ends), 0);
    task.abort();
    assert!(in_time(task).await.unwrap_err().is_cancelled());
    assert_eq!(count(&ends), 1);
}

#[tokio::test]
async fn test_base_client_context_propagates_cleanup_failure() {
    let (client, _) = Connected::new(FakeClient::default());
    let client: Arc<dyn ChatClient> = Arc::new(client);
    let error = client.close().await.unwrap_err();
    assert!(error.to_string().contains("close failed"), "{error}");
}

#[tokio::test]
async fn test_base_client_context_closes_after_early_stream_exit() {
    let fake = FakeClient::default();
    let (client, ends) = Connected::new(fake.clone());
    let play = Play::with_client(client, options(&[]));
    let mut stream = play.open(Delivery::Streamed).unwrap();
    let first = in_time(stream.next()).await.unwrap().unwrap();
    assert_ne!(first.text(), "");
    assert_eq!(count(&ends), 0);
    drop(stream);
    assert_eq!((count(&ends), fake.open_requests()), (1, 0));
}
