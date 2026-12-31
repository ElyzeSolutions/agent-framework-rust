//! A run in a task of its own.

use std::pin::Pin;
use std::task::{Context, Poll, ready};

use agent_framework_core::StopToken;
use agent_framework_core::types::{Error, ErrorKind, Result};
use futures_util::Stream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tracing::Instrument as _;

/// How many items wait for a slow reader. Then the work waits.
const ROOM: usize = 16;

/// Stops a run when it is dropped.
#[derive(Debug)]
#[must_use = "the run stops when this value is dropped"]
pub struct StopAtDrop(pub StopToken);

impl Drop for StopAtDrop {
    fn drop(&mut self) {
        self.0.stop("nobody reads the answer");
    }
}

/// Gives items to the reader of a [`Work`].
#[derive(Debug)]
pub struct Outlet<T>(mpsc::Sender<T>);

impl<T> Clone for Outlet<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Outlet<T> {
    /// Gives one item, and waits while the reader is behind. Without a reader it does nothing: the stop token says it to the run.
    pub async fn send(&self, item: T) {
        // The item is lost when nobody reads any more.
        let _ = self.0.send(item).await;
    }
}

/// Work in a task of its own, for example a run of an agent and the save of its session. This is the side of the reader.
///
/// When the reader is dropped, the token stops the run in order. The task goes on until its end, so it can save what it has. That is
/// the difference to a stream, which ends where it is.
///
/// As a stream it gives the items. When the work panics, the last item is an error.
#[derive(Debug)]
#[must_use = "the work stops when nobody reads it"]
pub struct Work<T> {
    items: mpsc::Receiver<T>,
    task: Option<JoinHandle<()>>,
    _stop: StopAtDrop,
}

impl<T: Send + 'static> Work<T> {
    /// Starts the work. It gets a side to write to, and it must follow the token.
    ///
    /// It needs a runtime of Tokio.
    pub fn start<F, B>(stop: StopToken, work: F) -> Self
    where
        F: FnOnce(Outlet<T>) -> B,
        B: Future<Output = ()> + Send + 'static,
    {
        let (out, items) = mpsc::channel(ROOM);
        let work = work(Outlet(out));
        Self {
            items,
            task: Some(tokio::spawn(work.in_current_span())),
            _stop: StopAtDrop(stop),
        }
    }
}

impl<T> Stream for Work<T> {
    type Item = Result<T>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if let Some(item) = ready!(self.items.poll_recv(context)) {
            return Poll::Ready(Some(Ok(item)));
        }
        let Some(task) = &mut self.task else {
            return Poll::Ready(None);
        };
        let end = ready!(Pin::new(task).poll(context));
        self.task = None;
        Poll::Ready(end.err().map(|error| {
            let text = "The agent stopped in the middle of its work.";
            Err(Error::new(ErrorKind::Agent, text).with_source(error))
        }))
    }
}
