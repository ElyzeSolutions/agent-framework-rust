//! `TestResponseStreamTransformHooks`: something changes each update.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::ChatResponseUpdate;
use futures_util::StreamExt as _;
use tokio::sync::Notify;

use super::{Events, Look, OnUpdate, numbered, read, read_texts, upper, within};

#[tokio::test]
async fn test_transform_hook_called_for_each_update() {
    let events = Events::default();
    let stream = numbered(3).watch(Look(events.clone()));
    stream.finish().await.unwrap();
    assert_eq!(events.all(), ["update", "update", "update", "end"]);
}

#[tokio::test]
async fn test_transform_hook_can_modify_update() {
    let mut stream = numbered(2).map_updates(upper);
    assert_eq!(read_texts(&mut stream).await, ["UPDATE_0", "UPDATE_1"]);
}

#[tokio::test]
async fn test_multiple_transform_hooks_chained() {
    let events = Events::default();
    let hook = |name: &'static str| {
        let events = events.clone();
        move |update: ChatResponseUpdate| {
            events.add(name);
            update
        }
    };
    let mut stream = numbered(2).map_updates(hook("a")).map_updates(hook("b"));
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["a", "b", "a", "b"]);
}

#[tokio::test]
async fn test_transform_hook_returning_none_keeps_previous() {
    let mut stream = numbered(2).watch(Look(Events::default()));
    assert_eq!(read_texts(&mut stream).await, ["update_0", "update_1"]);
}

#[tokio::test]
async fn test_with_transform_hook_fluent_api() {
    let events = Events::default();
    let log = events.clone();
    let mut stream = numbered(3).map_updates(move |update| {
        log.add("hook");
        update
    });
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["hook", "hook", "hook"]);
}

#[tokio::test]
async fn test_async_transform_hook() {
    let mut stream = numbered(2).watch(OnUpdate(|update: ChatResponseUpdate| async move {
        tokio::task::yield_now().await;
        let text = format!("async_{update}");
        Ok(ChatResponseUpdate::text_part(text))
    }));
    let expected = ["async_update_0", "async_update_1"];
    assert_eq!(read_texts(&mut stream).await, expected);
}

/// The reader stops waiting, adds a layer and waits again. The update is not lost, and it goes through the new layer.
#[tokio::test]
async fn test_transform_added_while_async_transform_waits_applies_to_current_update() {
    let release = Arc::new(Notify::new());
    let wait = Arc::clone(&release);
    let mut stream = numbered(1).watch(OnUpdate(move |update| {
        let wait = Arc::clone(&wait);
        async move {
            wait.notified().await;
            Ok(update)
        }
    }));
    let early = tokio::time::timeout(Duration::from_millis(5), stream.next()).await;
    assert!(early.is_err());

    let mut stream = stream.map_updates(upper);
    release.notify_one();
    let update = within(stream.next()).await.unwrap().unwrap();
    assert_eq!(update.text(), "UPDATE_0");
}
