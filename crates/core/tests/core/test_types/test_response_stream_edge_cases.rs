//! `TestResponseStreamEdgeCases`: a stream without updates, and all layers together.

use agent_framework_core::ResponseStream;

use super::{Events, Look, answer, combine, read, read_texts, updates};

#[tokio::test]
async fn test_empty_stream() {
    let mut stream = ResponseStream::from_updates(updates(0), combine);
    assert_eq!(read_texts(&mut stream).await, [""; 0]);
    assert_eq!(stream.finish().await.unwrap().text(), "");
}

#[tokio::test]
async fn test_hooks_not_called_on_empty_stream_iteration() {
    let events = Events::default();
    let stream = ResponseStream::from_updates(updates(0), combine);
    let mut stream = stream.watch(Look(events.clone()));
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["end"]);
}

#[tokio::test]
async fn test_cleanup_called_even_on_empty_stream() {
    let events = Events::default();
    let stream = ResponseStream::from_updates(updates(0), combine);
    let mut stream = stream.cleanup(events.later("cleanup"));
    read(&mut stream).await.unwrap();
    assert_eq!(events.all(), ["cleanup"]);
}

#[tokio::test]
async fn test_all_constructor_parameters() {
    let events = Events::default();
    let (transform, finalizer, result) = (events.clone(), events.clone(), events.clone());
    let stream = ResponseStream::from_updates(updates(1), Ok)
        .cleanup(events.later("cleanup"))
        .map_updates(move |update| {
            transform.add("transform");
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
    assert_eq!(stream.finish().await.unwrap().text(), "done");
    let expected = ["transform", "cleanup", "finalizer", "result"];
    assert_eq!(events.all(), expected);
}
