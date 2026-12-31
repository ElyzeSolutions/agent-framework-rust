//! The scope around each step of a stream.

use std::sync::{Arc, Mutex};

use agent_framework_core::ResponseStream;
use agent_framework_core::types::{Error, ErrorKind};
use futures_util::StreamExt as _;

type Numbers = ResponseStream<u8, Vec<u8>>;

/// Writes down when a scope starts and ends.
#[derive(Clone, Default)]
struct Notes(Arc<Mutex<Vec<&'static str>>>);

impl Notes {
    fn add(&self, note: &'static str) {
        self.0.lock().unwrap().push(note);
    }

    fn all(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }

    fn enter(&self) -> Scope {
        self.add("enter");
        Scope(self.clone())
    }

    /// Checks that each start has its end before the next start.
    fn assert_balanced(&self) {
        let notes = self.all();
        assert!(notes.len() >= 4);
        for pair in notes.chunks(2) {
            assert_eq!(pair, ["enter", "exit"]);
        }
    }

    /// Checks that the stream was made in a scope.
    fn assert_resolved_inside(&self) {
        let notes = self.all();
        let place = notes.iter().position(|note| *note == "resolving").unwrap();
        assert_eq!(notes[place - 1], "enter");
    }
}

struct Scope(Notes);

impl Drop for Scope {
    fn drop(&mut self) {
        self.0.add("exit");
    }
}

fn numbers(updates: Vec<Result<u8, Error>>) -> Numbers {
    ResponseStream::from_updates(futures_util::stream::iter(updates), Ok)
}

fn scoped(stream: Numbers, notes: &Notes) -> Numbers {
    let notes = notes.clone();
    stream.scope(move || notes.enter())
}

/// A stream that another call opens.
fn opened(notes: &Notes) -> Numbers {
    let inside = notes.clone();
    let stream = ResponseStream::from_future(async move {
        inside.add("resolving");
        Ok(numbers(vec![Ok(1)]))
    });
    scoped(stream, notes)
}

#[tokio::test]
async fn test_with_pull_context_manager_enters_and_exits_per_pull() {
    let notes = Notes::default();
    let mut stream = scoped(numbers(vec![Ok(1), Ok(2)]), &notes);
    let mut pulled = Vec::new();
    while let Some(update) = stream.next().await {
        pulled.push(update.unwrap());
    }
    assert_eq!(pulled, [1, 2]);
    notes.assert_balanced();
}

#[tokio::test]
async fn test_with_pull_context_manager_exits_on_iteration_error() {
    let notes = Notes::default();
    let error = Error::new(ErrorKind::InvalidValue, "boom");
    let stream = scoped(numbers(vec![Ok(1), Err(error)]), &notes);
    let error = stream.finish().await.unwrap_err();
    assert!(error.to_string().contains("boom"));
    notes.assert_balanced();
}

#[tokio::test]
async fn test_with_pull_context_manager_wraps_stream_resolution_via_await() {
    let notes = Notes::default();
    opened(&notes).ready().await.unwrap();
    notes.assert_resolved_inside();
}

#[tokio::test]
async fn test_with_pull_context_manager_wraps_stream_resolution_via_get_final_response() {
    let notes = Notes::default();
    assert_eq!(opened(&notes).finish().await.unwrap(), [1]);
    notes.assert_resolved_inside();
}
