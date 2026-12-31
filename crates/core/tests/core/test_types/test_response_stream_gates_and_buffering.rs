//! `TestResponseStreamGatesAndBuffering`: something refuses an update or an answer, and a stream that is held back until the end.
//!
//! A gate is a watch that gives an error. Before or after a change is its place in the chain.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, ErrorKind, Result};
use agent_framework_core::{ChatStream, ResponseStream};
use futures_util::StreamExt as _;
use futures_util::stream;
use serde_json::json;
use tokio::sync::Notify;

use super::{
    Events, OnAnswer, OnUpdate, Texts, combine, failure, joined, numbered, read, read_texts,
    some_texts, updates, within,
};

/// Python calls it `buffer_updates()`.
#[expect(
    clippy::unnecessary_wraps,
    reason = "the function has the form of a check"
)]
fn let_pass<F>(_: &F) -> Result<()> {
    Ok(())
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the function has the form of a change"
)]
fn twice(update: ChatResponseUpdate) -> Result<[ChatResponseUpdate; 2]> {
    Ok([update.clone(), update])
}

/// Notes each update and lets it pass, or refuses this one.
fn gate(events: &Events, name: &str, refused: &'static str) -> impl Fn(String) -> Checked + use<> {
    let (events, name) = (events.clone(), name.to_owned());
    move |value| {
        events.add(format!("{name}({value})"));
        let is_refused = value == refused;
        Box::pin(async move {
            tokio::task::yield_now().await;
            if is_refused {
                return Err(failure("blocked"));
            }
            Ok(value)
        })
    }
}

type Checked = agent_framework_core::BoxFuture<'static, Result<String>>;

#[tokio::test]
async fn test_constructor_runs_multiple_gates_around_transforms() {
    let events = Events::default();
    let see = |name| gate(&events, name, "nothing");
    let (transform, finalizer, result) = (events.clone(), events.clone(), events.clone());
    let source = some_texts(&["a"]);
    let mut stream: Texts = ResponseStream::from_updates(source, move |all| {
        finalizer.add("finalizer");
        Ok(all.concat())
    })
    .watch(OnUpdate(see("update_before_1")))
    .watch(OnUpdate(see("update_before_2")))
    .map_updates(move |value| {
        transform.add(format!("update_transform({value})"));
        value + "!"
    })
    .watch(OnUpdate(see("update_after")))
    .watch(OnAnswer::new(see("result_before")))
    .map_response(move |value| {
        result.add(format!("result_transform({value})"));
        Ok(value + "?")
    })
    .watch(OnAnswer::new(see("result_after")));

    assert_eq!(read(&mut stream).await.unwrap(), ["a!"]);
    assert_eq!(stream.finish().await.unwrap(), "a?");
    let expected = [
        "update_before_1(a)",
        "update_before_2(a)",
        "update_transform(a)",
        "update_after(a!)",
        "finalizer",
        "result_before(a)",
        "result_transform(a)",
        "result_after(a?)",
    ];
    assert_eq!(events.all(), expected);
}

#[tokio::test]
async fn test_async_update_and_result_gates_are_awaited() {
    let events = Events::default();
    let mut stream = joined(&["a"])
        .watch(OnUpdate(gate(&events, "update", "nothing")))
        .watch(OnAnswer::new(gate(&events, "result", "nothing")));
    assert_eq!(read(&mut stream).await.unwrap(), ["a"]);
    assert_eq!(stream.finish().await.unwrap(), "a");
    assert_eq!(events.all(), ["update(a)", "result(a)"]);
}

#[tokio::test]
async fn test_live_after_update_gate_does_not_expose_blocked_update() {
    let events = Events::default();
    let mut stream = joined(&["a", "b"])
        .map_updates(|text| text.to_uppercase())
        .watch(OnUpdate(gate(&events, "gate", "A")));
    let error = within(stream.next()).await.unwrap().unwrap_err();
    assert_eq!(error.to_string(), "blocked");
    assert!(stream.next().await.is_none());
    assert_eq!(events.all(), ["gate(A)"]);
}

#[tokio::test]
async fn test_buffered_after_update_gate_failure_releases_and_exposes_nothing() {
    let events = Events::default();
    let mut stream = joined(&["a", "b"])
        .cleanup(events.later("cleanup"))
        .map_updates(|text| text.to_uppercase())
        .watch(OnUpdate(gate(&events, "gate", "B")))
        .hold(let_pass);
    let first = within(stream.next()).await.unwrap();
    assert_eq!(first.unwrap_err().to_string(), "blocked");
    assert!(stream.next().await.is_none());
    assert_eq!(events.all(), ["gate(A)", "gate(B)", "cleanup"]);
}

#[tokio::test]
async fn test_buffered_result_replacement_rederives_release_updates() {
    let events = Events::default();
    let (before, after) = (events.clone(), events.clone());
    let mut stream = joined(&["a", "b"])
        .map_updates(|text| text + "!")
        .watch(OnUpdate(gate(&events, "gate", "nothing")))
        .hold_and_change(
            |answer: String| async move {
                before.add(format!("before({answer})"));
                Ok(Some("XY".to_owned()))
            },
            |answer| answer.chars().map(String::from).collect(),
        )
        .watch(OnUpdate(gate(&events, "gate", "nothing")))
        .hold(move |answer| {
            after.add(format!("after({answer})"));
            Ok(())
        });
    assert_eq!(read(&mut stream).await.unwrap(), ["X", "Y"]);
    assert_eq!(stream.finish().await.unwrap(), "XY");
    let expected = [
        "gate(a!)",
        "gate(b!)",
        "before(ab)",
        "gate(X)",
        "gate(Y)",
        "after(XY)",
    ];
    assert_eq!(events.all(), expected);
}

#[tokio::test]
async fn test_buffered_converter_preserves_unchanged_updates() {
    let events = Events::default();
    let log = events.clone();
    let properties = json!({"provider": "metadata"});
    let original = ChatResponseUpdate {
        continuation_token: Some(serde_json::from_value(json!({})).unwrap()),
        additional_properties: properties.as_object().cloned(),
        ..ChatResponseUpdate::text_part("a")
    };
    let source = stream::iter([Ok(original.clone())]);
    let mut stream = ResponseStream::from_updates(source, combine).hold_and_change(
        |_| async { Ok(None) },
        move |_: &ChatResponse| {
            log.add("converter");
            vec![ChatResponseUpdate::text_part("rebuilt")]
        },
    );
    assert_eq!(read(&mut stream).await.unwrap(), [original]);
    assert_eq!(stream.finish().await.unwrap().text(), "a");
    assert_eq!(events.all(), [""; 0]);
}

#[tokio::test]
async fn test_buffered_result_gate_failure_runs_cleanup_and_releases_nothing() {
    for is_read in [false, true] {
        let events = Events::default();
        let mut stream = joined(&["a"])
            .cleanup(events.later("cleanup"))
            .hold(|_| Err(failure("blocked result")));
        if is_read {
            assert!(within(stream.next()).await.unwrap().is_err());
        }
        let error = within(stream.finish()).await.unwrap_err();
        assert_eq!(error.to_string(), "blocked result");
        assert_eq!(events.all(), ["cleanup"]);
    }
}

#[tokio::test]
async fn test_buffered_cancellation_is_terminal() {
    let events = Events::default();
    let waiting = Arc::new(Notify::new());
    let reached = Arc::clone(&waiting);
    let endless = stream::once(async move {
        reached.notify_one();
        std::future::pending().await
    });
    let source = events.source(some_texts(&["a"]).chain(endless));
    let mut stream = ResponseStream::from_updates(source, |all: Vec<String>| Ok(all.concat()))
        .cleanup(events.later("cleanup"))
        .hold(let_pass);

    let stop = stream.stop_token().clone();
    let pull = tokio::spawn(async move {
        let first = stream.next().await.unwrap();
        (first, stream)
    });
    within(waiting.notified()).await;
    stop.stop("the reader has enough");
    let (first, mut stream) = within(pull).await.unwrap();
    assert_eq!(first.unwrap_err().kind(), ErrorKind::Cancelled);
    assert_eq!(events.all(), ["iterator", "cleanup"]);

    assert!(stream.next().await.is_none());
    let error = stream.finish().await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(events.all(), ["iterator", "cleanup"]);
}

#[tokio::test]
async fn test_live_result_replacement_does_not_rewrite_emitted_updates() {
    let mut stream = joined(&["a", "b"]).map_response(|_| Ok("XY".to_owned()));
    assert_eq!(read(&mut stream).await.unwrap(), ["a", "b"]);
    assert_eq!(stream.finish().await.unwrap(), "XY");
}

/// A layer that comes after the first read is around the others. It cannot change what the gates inside have seen.
#[tokio::test]
async fn test_buffering_helpers_freeze_content_configuration_on_first_pull() {
    let events = Events::default();
    let mut stream = joined(&["a", "b"])
        .watch(OnUpdate(gate(&events, "update", "nothing")))
        .map_updates(|text| text.to_uppercase())
        .watch(OnAnswer::new(gate(&events, "result", "nothing")))
        .hold(let_pass);
    assert_eq!(within(stream.next()).await.unwrap().unwrap(), "A");
    let gates = ["update(a)", "update(b)", "result(ab)"];
    assert_eq!(events.all(), gates);

    let mut stream = stream
        .map_response(|answer| Ok(answer + "?"))
        .watch(OnUpdate(gate(&events, "late", "nothing")));
    assert_eq!(read(&mut stream).await.unwrap(), ["B"]);
    assert_eq!(stream.finish().await.unwrap(), "ab?");
    assert_eq!(events.all()[..3], gates);
    assert_eq!(events.all()[3..], ["late(B)"]);
}

#[tokio::test]
async fn test_ordinary_stream_still_allows_late_transform_hooks() {
    let mut stream = joined(&["a", "b"]);
    assert_eq!(stream.next().await.unwrap().unwrap(), "a");
    let mut stream = stream.map_updates(|text| text.to_uppercase());
    assert_eq!(stream.next().await.unwrap().unwrap(), "B");
    assert_eq!(stream.finish().await.unwrap(), "ab");
}

#[tokio::test]
async fn test_buffered_map_preserves_inner_result_hooks() {
    let events = Events::default();
    let log = events.clone();
    let inner = numbered(2).map_response(move |answer| {
        log.add("inner");
        Ok(answer)
    });
    let mut outer = inner
        .expand(|update| Ok([update]), |updates, _| combine(updates))
        .hold(let_pass);
    assert_eq!(read_texts(&mut outer).await, ["update_0", "update_1"]);
    assert_eq!(outer.finish().await.unwrap().text(), "update_0update_1");
    assert_eq!(events.all(), ["inner"]);
}

#[tokio::test]
async fn test_buffered_flat_map_replays_every_outer_update() {
    let inner = ResponseStream::from_updates(updates(2), combine);
    let mut outer = inner
        .expand(twice, |updates, _| combine(updates))
        .hold(let_pass);
    let expected = ["update_0", "update_0", "update_1", "update_1"];
    assert_eq!(read_texts(&mut outer).await, expected);
    assert_eq!(outer.finish().await.unwrap().text(), expected.concat());
}

#[tokio::test]
async fn test_buffered_from_awaitable_resolves_source_once() {
    let events = Events::default();
    let log = events.clone();
    let mut stream = ChatStream::from_future(async move {
        log.add("resolved");
        Ok(numbered(1))
    })
    .hold(let_pass);
    assert_eq!(read_texts(&mut stream).await, ["update_0"]);
    assert_eq!(stream.finish().await.unwrap().text(), "update_0");
    assert_eq!(events.all(), ["resolved"]);
}
