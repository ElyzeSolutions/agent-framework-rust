//! `TestResponseStreamMapAndWithFinalizer`: a stream around another stream. `map`, `flat_map` and `with_finalizer` of Python are one
//! method here, `expand`.

use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Error, Result};
use agent_framework_core::{ChatStream, ResponseStream};

use super::{Events, OnUpdate, answer, combine, numbered, read, read_texts, updates};

/// The new updates alone make the answer.
fn combine_new(updates: Vec<ChatResponseUpdate>, _: ChatResponse) -> Result<ChatResponse> {
    combine(updates)
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the function has the form of a change"
)]
fn same(update: ChatResponseUpdate) -> Result<Option<ChatResponseUpdate>> {
    Ok(Some(update))
}

fn prefixed(update: &ChatResponseUpdate) -> ChatResponseUpdate {
    ChatResponseUpdate::text_part(format!("mapped_{update}"))
}

#[tokio::test]
async fn test_map_delegates_iteration() {
    let events = Events::default();
    let inner = ResponseStream::from_updates(events.source(updates(3)), combine);
    let mut outer = inner.expand(same, combine_new);
    let texts = read_texts(&mut outer).await;
    assert_eq!(texts, ["update_0", "update_1", "update_2"]);
    assert_eq!(events.all(), ["iterator"]);
}

#[tokio::test]
async fn test_map_transforms_updates() {
    let mut outer = numbered(2).expand(|update| Ok([prefixed(&update)]), combine_new);
    let texts = read_texts(&mut outer).await;
    assert_eq!(texts, ["mapped_update_0", "mapped_update_1"]);
}

/// `convert` changes the final answer of the inner stream, `expand` makes a new one. So no answer has the wrong type.
#[tokio::test]
async fn test_map_requires_finalizer() {
    let outer = numbered(2).expand(same, combine_new);
    assert_eq!(outer.finish().await.unwrap().text(), "update_0update_1");
    let outer = numbered(2).convert(|update| update.text().len(), |answer| answer.text().len());
    assert_eq!(outer.finish().await.unwrap(), 16);
}

#[tokio::test]
async fn test_map_calls_inner_result_hooks() {
    let events = Events::default();
    let log = events.clone();
    let inner = numbered(2).map_response(move |found| {
        log.add("inner");
        Ok(answer(format!("hooked_{found}")))
    });
    let outer = inner.expand(same, |updates, inner: ChatResponse| {
        assert_eq!(inner.text(), "hooked_update_0update_1");
        combine(updates)
    });
    assert_eq!(outer.finish().await.unwrap().text(), "update_0update_1");
    assert_eq!(events.all(), ["inner"]);
}

#[tokio::test]
async fn test_with_finalizer_calls_inner_finalizer() {
    let events = Events::default();
    let log = events.clone();
    let inner = ResponseStream::from_updates(updates(2), move |_| {
        log.add("inner");
        Ok(answer("inner_result"))
    });
    let outer = inner.expand(same, combine_new);
    assert_eq!(outer.finish().await.unwrap().text(), "update_0update_1");
    assert_eq!(events.all(), ["inner"]);
}

#[tokio::test]
async fn test_with_finalizer_plus_result_hooks() {
    let outer = numbered(2)
        .expand(same, combine_new)
        .map_response(|found| Ok(answer(format!("outer_{found}"))));
    let text = outer.finish().await.unwrap().text();
    assert_eq!(text, "outer_update_0update_1");
}

#[tokio::test]
async fn test_map_with_finalizer() {
    let mut outer = numbered(2).expand(|update| Ok([prefixed(&update)]), combine_new);
    let texts = read_texts(&mut outer).await;
    assert_eq!(texts, ["mapped_update_0", "mapped_update_1"]);
    let text = outer.finish().await.unwrap().text();
    assert_eq!(text, "mapped_update_0mapped_update_1");
}

#[tokio::test]
async fn test_flat_map_expands_updates() {
    let expand = |update: ChatResponseUpdate| {
        let extra = ChatResponseUpdate::text_part(format!("{update}_extra"));
        Ok(vec![update, extra])
    };
    let mut outer = numbered(2).expand(expand, combine_new);
    let expected = ["update_0", "update_0_extra", "update_1", "update_1_extra"];
    assert_eq!(read_texts(&mut outer).await, expected);
    assert_eq!(outer.finish().await.unwrap().text(), expected.concat());
}

#[tokio::test]
async fn test_flat_map_skips_empty_mappings() {
    let keep_odd = |update: ChatResponseUpdate| Ok((update.text() == "update_1").then_some(update));
    let mut outer = numbered(3).expand(keep_odd, combine_new);
    assert_eq!(read_texts(&mut outer).await, ["update_1"]);
    assert_eq!(outer.finish().await.unwrap().text(), "update_1");
}

#[tokio::test]
async fn test_flat_map_calls_inner_result_hooks() {
    let events = Events::default();
    let log = events.clone();
    let inner = numbered(2).map_response(move |answer| {
        log.add("inner");
        Ok(answer)
    });
    let outer = inner.expand(|update| Ok(vec![update]), combine_new);
    outer.finish().await.unwrap();
    assert_eq!(events.all(), ["inner"]);
}

#[tokio::test]
async fn test_outer_transform_hooks_independent() {
    let events = Events::default();
    let hook = |name: &'static str| {
        let events = events.clone();
        move |update: ChatResponseUpdate| {
            events.add(name);
            update
        }
    };
    let inner = numbered(2).map_updates(hook("inner"));
    let mut outer = inner.expand(same, combine_new).map_updates(hook("outer"));
    read(&mut outer).await.unwrap();
    assert_eq!(events.all(), ["inner", "outer", "inner", "outer"]);
}

#[tokio::test]
async fn test_preserves_single_consumption() {
    let events = Events::default();
    let log = events.clone();
    let inner = ChatStream::from_future(async move {
        log.add("opened");
        Ok(numbered(2))
    });
    let mut outer = inner.expand(same, combine_new);
    assert_eq!(events.all(), [""; 0]);
    read(&mut outer).await.unwrap();
    outer.finish().await.unwrap();
    assert_eq!(events.all(), ["opened"]);
}

#[tokio::test]
async fn test_async_map_transform() {
    let change = OnUpdate(|update: ChatResponseUpdate| async move {
        tokio::task::yield_now().await;
        Ok(ChatResponseUpdate::text_part(format!("async_{update}")))
    });
    let mut outer = numbered(2).watch(change).expand(same, combine_new);
    let expected = ["async_update_0", "async_update_1"];
    assert_eq!(read_texts(&mut outer).await, expected);
    assert_eq!(outer.finish().await.unwrap().text(), expected.concat());
}

#[tokio::test]
async fn test_from_awaitable() {
    let task = tokio::spawn(async { numbered(2) });
    for mut outer in [
        ChatStream::from_future(async { Ok(numbered(2)) }),
        ChatStream::from_future(async move { task.await.map_err(Error::other) }),
        ChatStream::from_future(std::future::ready(Ok(numbered(2)))),
    ] {
        assert_eq!(read_texts(&mut outer).await, ["update_0", "update_1"]);
        assert_eq!(outer.finish().await.unwrap().text(), "update_0update_1");
    }
}
