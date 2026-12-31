//! `TestResponseStreamExecutionOrder`: updates, cleanup, finalizer, answer.

use agent_framework_core::ResponseStream;

use super::{Events, answer, read, updates};

#[tokio::test]
async fn test_execution_order_iteration_then_finalize() {
    let events = Events::default();
    let (transform, finalizer, result) = (events.clone(), events.clone(), events.clone());
    let mut stream = ResponseStream::from_updates(updates(2), Ok)
        .cleanup(events.later("cleanup"))
        .map_updates(move |update| {
            transform.add(format!("transform_{update}"));
            update
        })
        .expand(
            |update| Ok(Some(update)),
            move |_, _| {
                finalizer.add("finalizer");
                Ok(answer("done"))
            },
        )
        .map_response(move |answer| {
            result.add("result");
            Ok(answer)
        });
    read(&mut stream).await.unwrap();
    stream.finish().await.unwrap();
    let expected = [
        "transform_update_0",
        "transform_update_1",
        "cleanup",
        "finalizer",
        "result",
    ];
    assert_eq!(events.all(), expected);
}

/// The source itself is closed before the finalizer too, so its connection is free.
#[tokio::test]
async fn test_cleanup_runs_before_finalizer_on_direct_finalize() {
    let events = Events::default();
    let finalizer = events.clone();
    let stream = ResponseStream::from_updates(events.source(updates(2)), move |_| {
        finalizer.add("finalizer");
        Ok(answer("done"))
    });
    stream.finish().await.unwrap();
    assert_eq!(events.all(), ["iterator", "finalizer"]);

    let events = Events::default();
    let finalizer = events.clone();
    let stream = ResponseStream::from_updates(updates(2), Ok)
        .cleanup(events.later("cleanup"))
        .expand(
            |update| Ok(Some(update)),
            move |_, _| {
                finalizer.add("finalizer");
                Ok(answer("done"))
            },
        );
    stream.finish().await.unwrap();
    assert_eq!(events.all(), ["cleanup", "finalizer"]);
}
