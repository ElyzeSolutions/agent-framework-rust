//! `TestResponseStreamCleanupHooks`: a stream ends, fails or is closed.
//!
//! Python closes the source with `aclose`. Here the source is dropped, or it is a function that ends in order by itself.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponseUpdate, Error, ErrorKind, Result};
use agent_framework_core::{ResponseStream, StopToken, StreamWatch};
use futures_util::stream::{self, Stream, StreamExt as _};
use tokio::sync::Notify;

use super::logs::warnings_of;
use super::{
    Events, OnUpdate, Texts, cancelled, combine, failure, joined, numbered, read, some_texts,
    updates, within,
};

/// Two updates. The event `iterator` comes when the source is closed.
fn two(events: &Events) -> impl Stream<Item = Result<ChatResponseUpdate>> + Send + 'static {
    events.source(updates(2))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "the function has the form of a change"
)]
fn same(update: ChatResponseUpdate) -> Result<Option<ChatResponseUpdate>> {
    Ok(Some(update))
}

#[tokio::test]
async fn test_close_closes_iterator_and_runs_cleanup_once() {
    let events = Events::default();
    let mut stream =
        ResponseStream::from_updates(two(&events), Ok).cleanup(events.later("cleanup"));
    stream.next().await.unwrap().unwrap();
    within(stream.close()).await.unwrap();
    within(stream.close()).await.unwrap();
    assert_eq!(events.all(), ["iterator", "cleanup"]);
}

#[tokio::test]
async fn test_close_closes_wrapped_stream() {
    let events = Events::default();
    let inner = ResponseStream::from_updates(two(&events), Ok).cleanup(events.later("inner"));
    let mut outer = inner
        .expand(same, |updates, _| combine(updates))
        .cleanup(events.later("outer"));
    outer.next().await.unwrap().unwrap();
    within(outer.close()).await.unwrap();
    assert_eq!(events.all(), ["iterator", "inner", "outer"]);
}

/// A drop has no async code. So a reader closes the stream for work that must wait, and a drop closes the source and drops the
/// watches after it.
#[tokio::test]
async fn test_async_with_break_closes_iterator() {
    struct Watch(#[expect(dead_code, reason = "only its drop counts")] super::AtDrop);
    impl<U: Send + 'static, F: Send + 'static> StreamWatch<U, F> for Watch {}

    let events = Events::default();
    let mut stream =
        ResponseStream::from_updates(two(&events), Ok).cleanup(events.later("cleanup"));
    if let Some(update) = stream.next().await {
        update.unwrap();
    }
    within(stream.close()).await.unwrap();
    assert_eq!(events.all(), ["iterator", "cleanup"]);

    let events = Events::default();
    let watch = Watch(events.at_drop("watch"));
    {
        let mut stream = ResponseStream::from_updates(two(&events), Ok).watch(watch);
        if let Some(update) = stream.next().await {
            update.unwrap();
        }
    }
    assert_eq!(events.all(), ["iterator", "watch"]);
}

#[tokio::test]
async fn test_transform_hook_error_closes_iterator() {
    let events = Events::default();
    let mut stream = ResponseStream::from_updates(two(&events), Ok)
        .watch(OnUpdate(|_| async { Err(failure("hook blew up")) }));
    let error = read(&mut stream).await.unwrap_err();
    assert_eq!(error.to_string(), "hook blew up");
    assert_eq!(events.all(), ["iterator"]);
}

/// A reader cancels its work with the token, or its whole task ends.
#[tokio::test]
async fn test_cancellation_closes_iterator() {
    for with_token in [true, false] {
        let events = Events::default();
        let suspended = Arc::new(Notify::new());
        let reached = Arc::clone(&suspended);
        let endless = stream::once(async move {
            reached.notify_one();
            std::future::pending().await
        });
        let source = events.source(updates(1).chain(endless));
        let mut stream = ResponseStream::from_updates(source, Ok).cleanup(events.later("cleanup"));
        let stop = stream.stop_token().clone();
        let task = tokio::spawn(async move { read(&mut stream).await });
        within(suspended.notified()).await;
        if with_token {
            stop.stop("the person left");
            let error = within(task).await.unwrap().unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Cancelled);
            assert_eq!(events.all(), ["iterator", "cleanup"]);
        } else {
            task.abort();
            assert!(within(task).await.unwrap_err().is_cancelled());
            assert_eq!(events.all(), ["iterator"]);
        }
    }
}

/// Python runs the cleanup first here. In Rust the source always ends first, so no request goes on during the cleanup.
#[tokio::test]
async fn test_cancelled_error_from_hook_closes_iterator() {
    let events = Events::default();
    let mut stream = ResponseStream::from_updates(two(&events), Ok)
        .cleanup(events.later("cleanup"))
        .watch(OnUpdate(|_| async { Err(cancelled()) }));
    let error = read(&mut stream).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(events.all(), ["iterator", "cleanup"]);
}

#[tokio::test]
async fn test_cancelled_error_from_map_transform_closes_inner_stream() {
    let events = Events::default();
    let inner = ResponseStream::from_updates(two(&events), Ok);
    let change = |_| -> Result<Option<ChatResponseUpdate>> { Err(cancelled()) };
    let mut outer = inner.expand(change, |updates, _| combine(updates));
    let error = read(&mut outer).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(events.all(), ["iterator"]);
}

#[tokio::test]
async fn test_cleanup_hook_called_after_iteration() {
    let events = Events::default();
    let mut stream = numbered(2).cleanup(events.later("cleanup"));
    for _ in 0..2 {
        stream.next().await.unwrap().unwrap();
    }
    assert_eq!(events.all(), [""; 0]);
    assert!(stream.next().await.is_none());
    assert_eq!(events.all(), ["cleanup"]);
}

#[tokio::test]
async fn test_cleanup_hook_called_only_once() {
    let events = Events::default();
    let mut stream = numbered(2).cleanup(events.later("cleanup"));
    read(&mut stream).await.unwrap();
    stream.finish().await.unwrap();
    assert_eq!(events.all(), ["cleanup"]);
}

#[tokio::test]
async fn test_multiple_cleanup_hooks() {
    let events = Events::default();
    let mut stream = numbered(1)
        .cleanup(events.later("a"))
        .cleanup(events.later("b"));
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["a", "b"]);
}

/// A layer can come after the first read.
#[tokio::test]
async fn test_with_cleanup_hook_fluent_api() {
    let events = Events::default();
    let mut stream = numbered(2);
    stream.next().await.unwrap().unwrap();
    let mut stream = stream.cleanup(events.later("cleanup"));
    assert_eq!(read(&mut stream).await.unwrap().len(), 1);
    assert_eq!(events.all(), ["cleanup"]);
}

#[tokio::test]
async fn test_async_cleanup_hook() {
    let events = Events::default();
    let work = events.later("cleanup");
    let mut stream = numbered(2).cleanup(async move {
        tokio::task::yield_now().await;
        work.await
    });
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["cleanup"]);
}

#[tokio::test]
async fn test_transform_hook_raising_runs_cleanup() {
    // The cleanup runs on both sides of the hook.
    let events = Events::default();
    let mut stream = numbered(1)
        .cleanup(events.later("inside"))
        .watch(OnUpdate(|_| async { Err(failure("hook error")) }))
        .cleanup(events.later("outside"));
    let error = read(&mut stream).await.unwrap_err();
    assert_eq!(error.to_string(), "hook error");
    assert_eq!(events.all(), ["inside", "outside"]);
}

#[tokio::test]
async fn test_mapper_raising_runs_cleanup() {
    let events = Events::default();
    let change = |_| -> Result<Option<ChatResponseUpdate>> { Err(failure("mapper error")) };
    let mut outer = numbered(1)
        .cleanup(events.later("inside"))
        .expand(change, |updates, _| combine(updates))
        .cleanup(events.later("outside"));
    let error = read(&mut outer).await.unwrap_err();
    assert_eq!(error.to_string(), "mapper error");
    assert_eq!(events.all(), ["inside", "outside"]);
}

/// Python calls the two forms `live` and `buffered`.
fn held_if(held: bool, stream: Texts) -> Texts {
    if held {
        stream.hold(|_| Ok(()))
    } else {
        stream
    }
}

fn both_ends() -> impl Iterator<Item = (bool, Error)> {
    [false, true]
        .into_iter()
        .flat_map(|held| [(held, failure("operation failed")), (held, cancelled())])
}

/// `_FailingCloseIterator` of Python: it gives one text. Then it fails, or it waits for the stop and its own cleanup fails.
fn failing_source(waits: bool, error: Error) -> Texts {
    let stop = StopToken::new();
    let stopped = stop.clone();
    ResponseStream::generate_with(stop, move |out| async move {
        out.send("first".to_owned()).await;
        if waits {
            stopped.stopped().await;
        }
        Err(error)
    })
}

#[test]
fn test_primary_error_survives_cleanup_failure() {
    let second = || failure("cleanup failed");
    for (held, primary) in both_ends() {
        for by_source in [true, false] {
            let events = Events::default();
            let stream = if by_source {
                // The source works still when the error comes, so it ends in order, and that fails.
                let refused = primary.clone();
                failing_source(true, second())
                    .cleanup(events.later("cleanup"))
                    .watch(OnUpdate(move |_| std::future::ready(Err(refused.clone()))))
            } else {
                let source = some_texts(&["first"]).chain(stream::iter([Err(primary.clone())]));
                ResponseStream::from_updates(source, |all| Ok(all.concat()))
                    .cleanup(events.later_fail("cleanup", second()))
            };
            let mut stream = held_if(held, stream);
            let (error, warnings) = warnings_of(async {
                let error = read(&mut stream).await.unwrap_err();
                assert!(stream.next().await.is_none());
                within(stream.close()).await.unwrap();
                error
            });
            assert!(error.is_same(&primary), "{error}");
            assert_eq!(events.all(), ["cleanup"]);
            assert_eq!(warnings, 1);
            let (again, _) = warnings_of(stream.finish());
            assert!(again.unwrap_err().is_same(&primary));
        }
    }
}

/// `async with` of Python is the scope of the value here: an error in the scope drops the stream. A program can also close it. Then it
/// has both errors, and none hides the other one.
#[tokio::test]
async fn test_context_body_error_survives_close_failure() {
    async fn body(stream: &mut Texts, error: Error) -> Result<()> {
        assert_eq!(stream.next().await.unwrap()?, "first");
        Err(error)
    }
    for (closes, primary) in both_ends() {
        let events = Events::default();
        let source = events.source(some_texts(&["first", "second"]));
        let mut stream = ResponseStream::from_updates(source, |all| Ok(all.concat()))
            .cleanup(events.later_fail("cleanup", failure("close failed")));
        let error = within(body(&mut stream, primary.clone())).await;
        assert!(error.unwrap_err().is_same(&primary));
        if closes {
            let second = within(stream.close()).await.unwrap_err();
            assert_eq!(second.to_string(), "close failed");
            assert_eq!(events.all(), ["iterator", "cleanup"]);
        } else {
            drop(stream);
            assert_eq!(events.all(), ["iterator"]);
        }
    }
}

#[tokio::test]
async fn test_cleanup_failure_without_body_error_is_reported() {
    for by_source in [true, false] {
        for release in ["close", "complete", "buffered_complete"] {
            let events = Events::default();
            let error = failure("cleanup failed");
            let stream = if by_source {
                let stream = failing_source(release == "close", error.clone());
                stream.cleanup(events.later("cleanup"))
            } else {
                joined(&["first", "second"]).cleanup(events.later_fail("cleanup", error.clone()))
            };
            let mut stream = held_if(release == "buffered_complete", stream);
            let end = if release == "close" {
                stream.next().await.unwrap().unwrap();
                within(stream.close()).await
            } else {
                read(&mut stream).await.map(drop)
            };
            assert!(end.unwrap_err().is_same(&error), "{by_source} {release}");
            assert_eq!(events.all(), ["cleanup"]);
        }
    }
}

#[tokio::test]
async fn test_finalizer_error_survives_close_failure() {
    for held in [false, true] {
        let events = Events::default();
        let primary = Error::new(ErrorKind::InvalidValue, "finalizer failed");
        let error = primary.clone();
        let source = events.source(some_texts(&["first"]));
        let stream = ResponseStream::from_updates(source, move |_| Err(error))
            .cleanup(events.later_fail("cleanup", failure("close failed")));
        let mut stream = held_if(held, stream);
        let error = read(&mut stream).await.unwrap_err();
        assert!(error.is_same(&primary), "{error}");
        within(stream.close()).await.unwrap();
        assert_eq!(events.all(), ["iterator", "cleanup"]);
    }
}

/// The cleanup waits after an error, and then the task of the reader ends. It ends at once.
#[tokio::test]
async fn test_new_cancellation_during_error_cleanup_propagates() {
    for held in [false, true] {
        let events = Events::default();
        let waiting = Arc::new(Notify::new());
        let reached = Arc::clone(&waiting);
        let started = events.later("cleanup");
        let after = events.later("never");
        let stream = failing_source(false, failure("operation failed")).cleanup(async move {
            started.await?;
            reached.notify_one();
            std::future::pending::<()>().await;
            after.await
        });
        let mut stream = held_if(held, stream);
        let task = tokio::spawn(async move { read(&mut stream).await });
        within(waiting.notified()).await;
        task.abort();
        assert!(within(task).await.unwrap_err().is_cancelled());
        assert_eq!(events.all(), ["cleanup"]);
    }
}

/// Python has a second case, a cancellation of the task that closes. Here that task drops the stream.
#[test]
fn test_iterator_close_error_survives_cleanup_hook_failure() {
    let events = Events::default();
    let primary = failure("iterator close failed");
    let cleanup = events.later_fail("cleanup", failure("cleanup hook failed"));
    let (error, warnings) = warnings_of(async {
        let mut stream = failing_source(true, primary.clone()).cleanup(cleanup);
        stream.next().await.unwrap().unwrap();
        within(stream.close()).await.unwrap_err()
    });
    assert!(error.is_same(&primary), "{error}");
    assert_eq!(events.all(), ["cleanup"]);
    assert_eq!(warnings, 1);
}

#[tokio::test]
async fn test_buffered_error_hook_failure_does_not_skip_cleanup() {
    let events = Events::default();
    let primary = failure("release failed");
    let error = primary.clone();
    let source = events.source(some_texts(&["first"]));
    let mut stream = ResponseStream::from_updates(source, |all| Ok(all.concat()))
        .hold(move |_: &String| Err(error))
        .cleanup(events.later_fail("error hook", failure("error hook failed")))
        .cleanup(events.later("cleanup"));
    let error = within(stream.next()).await.unwrap().unwrap_err();
    assert!(error.is_same(&primary), "{error}");
    assert!(stream.next().await.is_none());
    assert_eq!(events.all(), ["iterator", "error hook", "cleanup"]);
}
