//! `TestResponseStreamBasicIteration`: read the updates and the final answer.

use agent_framework_core::ResponseStream;
use futures_util::StreamExt as _;
use futures_util::stream;
use serde_json::json;

use super::{Events, combine, numbered, read, read_texts, updates};
use agent_framework_core::types::ChatResponseUpdate;

#[tokio::test]
async fn test_iterate_collects_updates() {
    let mut stream = numbered(3);
    let texts = read_texts(&mut stream).await;
    assert_eq!(texts, ["update_0", "update_1", "update_2"]);
}

#[tokio::test]
async fn test_stream_consumed_after_iteration() {
    let mut stream = numbered(2);
    read(&mut stream).await.unwrap();
    assert!(stream.next().await.is_none());
    assert!(stream.next().await.is_none());
}

#[tokio::test]
async fn test_get_final_response_after_iteration() {
    let mut stream = numbered(3);
    read(&mut stream).await.unwrap();
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "update_0update_1update_2");
}

#[tokio::test]
async fn test_get_final_response_without_iteration() {
    let answer = numbered(3).finish().await.unwrap();
    assert_eq!(answer.text(), "update_0update_1update_2");
}

/// Python keeps the updates in the stream. Here the reader has them.
#[tokio::test]
async fn test_updates_property_returns_collected() {
    let mut stream = numbered(2);
    let updates = read(&mut stream).await.unwrap();
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0].text(), "update_0");
    assert_eq!(updates[1].text(), "update_1");
}

/// All scopes are open while the source works. The one that is added last is around the others. A scope can also open one more for the
/// step that starts.
#[tokio::test]
async fn test_pull_context_added_by_factory_applies_to_current_pull() {
    let events = Events::default();
    let log = events.clone();
    let source = stream::iter([()]).map(move |()| {
        log.add("pull");
        Ok(ChatResponseUpdate::text_part("update"))
    });
    let scope = |enter: &'static str, exit: &'static str| {
        let events = events.clone();
        move || {
            events.add(enter);
            events.at_drop(exit)
        }
    };
    let from_inside = scope("added_enter", "added_exit");
    let open = scope("initial_enter", "initial_exit");
    let mut stream = ResponseStream::from_updates(source, combine)
        .scope(scope("own_enter", "own_exit"))
        .scope(move || {
            let initial = open();
            // A tuple drops its values in their order.
            (from_inside(), initial)
        });

    stream.next().await.unwrap().unwrap();
    let one_step = [
        "initial_enter",
        "added_enter",
        "own_enter",
        "pull",
        "own_exit",
        "added_exit",
        "initial_exit",
    ];
    assert_eq!(events.all(), one_step);
}

#[tokio::test]
async fn test_auto_finalize_on_iteration_completion() {
    let events = Events::default();
    let log = events.clone();
    let mut stream = ResponseStream::from_updates(updates(2), move |updates| {
        log.add("finalizer");
        combine(updates)
    });
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["finalizer"]);
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "update_0update_1");
}

#[tokio::test]
async fn test_auto_finalize_runs_result_hooks() {
    let events = Events::default();
    let log = events.clone();
    let mut stream = numbered(2).map_response(move |mut answer| {
        log.add("hook");
        let properties = &mut answer.additional_properties;
        properties.insert("auto_finalized".to_owned(), json!(true));
        Ok(answer)
    });
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["hook"]);
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.additional_properties["auto_finalized"], true);
}

/// The final answer moves to the caller, so nobody can ask for it two times.
#[tokio::test]
async fn test_get_final_response_idempotent_after_auto_finalize() {
    let events = Events::default();
    let log = events.clone();
    let mut stream = ResponseStream::from_updates(updates(2), move |updates| {
        log.add("finalizer");
        combine(updates)
    });
    read(&mut stream).await.unwrap();
    assert!(stream.next().await.is_none());
    let answer = stream.finish().await.unwrap();
    assert_eq!(answer.text(), "update_0update_1");
    assert_eq!(events.all(), ["finalizer"]);
}
