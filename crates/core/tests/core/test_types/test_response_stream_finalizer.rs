//! `TestResponseStreamFinalizer`: what makes the final answer.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::ChatResponseUpdate;
use agent_framework_core::{ChatStream, ResponseStream};
use futures_util::StreamExt as _;

use super::{Events, answer, read, updates};

#[tokio::test]
async fn test_finalizer_receives_all_updates() {
    let received = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&received);
    let stream = ResponseStream::from_updates(updates(3), move |updates| {
        *store.lock().unwrap() = updates;
        Ok(answer("done"))
    });
    stream.finish().await.unwrap();
    let received = received.lock().unwrap();
    let texts: Vec<_> = received.iter().map(ChatResponseUpdate::text).collect();
    assert_eq!(texts, ["update_0", "update_1", "update_2"]);
}

/// Without a function of its own, the list of the updates is the answer.
#[tokio::test]
async fn test_no_finalizer_returns_updates() {
    let answer = ResponseStream::from_updates(updates(2), Ok).finish();
    let updates = answer.await.unwrap();
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0].text(), "update_0");
    assert_eq!(updates[1].text(), "update_1");
}

#[tokio::test]
async fn test_async_finalizer() {
    let stream: ChatStream = ResponseStream::generate(|out| async move {
        let mut text = String::new();
        let mut source = updates(2);
        while let Some(update) = source.next().await {
            let update = update?;
            text += &update.text();
            out.send(update).await;
        }
        tokio::task::yield_now().await;
        Ok(answer(format!("async_{text}")))
    });
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "async_update_0update_1");
}

#[tokio::test]
async fn test_finalized_only_once() {
    let events = Events::default();
    let log = events.clone();
    let mut stream = ResponseStream::from_updates(updates(2), move |_| {
        log.add("finalizer");
        Ok(answer("done"))
    });
    read(&mut stream).await.unwrap();
    assert!(stream.next().await.is_none());
    stream.finish().await.unwrap();
    assert_eq!(events.all(), ["finalizer"]);
}
