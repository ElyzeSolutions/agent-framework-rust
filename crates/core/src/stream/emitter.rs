//! Turns an async function into a stream, without a task and without a channel.
//!
//! The function runs only while the reader waits for the next update. [`Emitter::send`] ends when the reader wants the update after
//! it. So a slow reader slows the function, and a dropped reader drops the function with all that it owns: the request to the model
//! and each tool that runs.

use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use agent_framework_types::Result;
use futures_core::Stream;

use super::cancelled;
use crate::stop::StopWait;
use crate::{BoxFuture, StopToken};

/// One step of a stream.
pub(super) enum Part<U, F> {
    Update(U),
    Final(F),
}

struct Place<U> {
    update: Option<U>,
    /// How many updates went in and out. A sender waits until its own number is out.
    sent: u64,
    taken: u64,
    waiting: Vec<Waker>,
    /// Who reads the stream. A sender in another task wakes it.
    reader: Option<Waker>,
    /// The reader runs the function now and looks for an update after it.
    is_looking: bool,
    /// The function ended or the stream was dropped. Nobody takes an update any more.
    is_closed: bool,
}

struct Slot<U>(Mutex<Place<U>>);

impl<U> Slot<U> {
    fn lock(&self) -> MutexGuard<'_, Place<U>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The reader goes to look for an update.
    fn look(&self, reader: &Waker) {
        let mut place = self.lock();
        place.is_looking = true;
        let is_known = place.reader.as_ref().is_some_and(|it| it.will_wake(reader));
        let old = if is_known {
            None
        } else {
            place.reader.replace(reader.clone())
        };
        // The last waker of a task can drop its work, and that work can use this place.
        drop(place);
        drop(old);
    }

    /// Takes the update. Without one, the next sender wakes the reader.
    fn take(&self, reader: &Waker) -> Option<U> {
        let mut place = self.lock();
        place.is_looking = false;
        let update = place.update.take()?;
        place.taken += 1;
        let waiting = std::mem::take(&mut place.waiting);
        drop(place);
        // The reader polls the function again when it wants the next update. Only a sender with a waker of its own, inside a
        // group of futures, must be woken.
        for waker in waiting {
            if !waker.will_wake(reader) {
                waker.wake();
            }
        }
        Some(update)
    }

    /// Ends each wait of a sender: nobody reads any more.
    fn close(&self) {
        let mut place = self.lock();
        place.is_closed = true;
        let waiting = std::mem::take(&mut place.waiting);
        let rest = (place.update.take(), place.reader.take());
        drop(place);
        drop(rest);
        waiting.into_iter().for_each(Waker::wake);
    }
}

/// Gives updates to the reader of a stream. All copies write to the same stream.
pub struct Emitter<U>(Arc<Slot<U>>);

impl<U> Clone for Emitter<U> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<U> fmt::Debug for Emitter<U> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Emitter")
    }
}

impl<U> Emitter<U> {
    fn new() -> Self {
        Self(Arc::new(Slot(Mutex::new(Place {
            update: None,
            sent: 0,
            taken: 0,
            waiting: Vec::new(),
            reader: None,
            is_looking: false,
            is_closed: false,
        }))))
    }

    /// True when nobody reads any more: the function ended, or its stream was stopped or dropped.
    ///
    /// Only a task of its own can see this. It should end then.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.0.lock().is_closed
    }

    /// Gives one update to the reader and waits until the reader wants more.
    ///
    /// Another task can call it too. When nobody reads any more, the update is dropped and the wait ends.
    pub async fn send(&self, update: U) {
        let mut update = Some(update);
        let mut number = 0;
        let mut has_paused = false;
        std::future::poll_fn(|context| {
            let mut place = self.0.lock();
            if place.is_closed {
                drop(place);
                // A task that sends for ever must not keep its thread for itself.
                if std::mem::replace(&mut has_paused, true) {
                    return Poll::Ready(());
                }
                context.waker().wake_by_ref();
                return Poll::Pending;
            }
            let mut reader = None;
            if update.is_some() && place.update.is_none() {
                place.update = update.take();
                place.sent += 1;
                number = place.sent;
                if !place.is_looking {
                    reader.clone_from(&place.reader);
                }
            }
            if update.is_none() && place.taken >= number {
                return Poll::Ready(());
            }
            if !place
                .waiting
                .iter()
                .any(|waker| waker.will_wake(context.waker()))
            {
                place.waiting.push(context.waker().clone());
            }
            drop(place);
            if let Some(reader) = reader {
                reader.wake();
            }
            Poll::Pending
        })
        .await;
    }
}

/// The stream side of an [`Emitter`].
pub(super) struct Live<U, F> {
    body: Option<BoxFuture<'static, Result<F>>>,
    end: Option<Result<F>>,
    slot: Arc<Slot<U>>,
    /// When this token stops, the function is dropped at once. A function that stops in order by itself has none here.
    stop: Option<StopWait>,
}

impl<U: Send + 'static, F: 'static> Live<U, F> {
    pub(super) fn new<M, B>(make: M, stop: Option<StopToken>) -> Self
    where
        M: FnOnce(Emitter<U>) -> B + Send + 'static,
        B: Future<Output = Result<F>> + Send + 'static,
    {
        let emitter = Emitter::new();
        let slot = Arc::clone(&emitter.0);
        // `make` runs inside the future, so nothing starts before the first read.
        let body = Box::pin(async move { make(emitter).await });
        Self {
            body: Some(body),
            end: None,
            slot,
            stop: stop.map(|stop| stop.wait()),
        }
    }
}

impl<U, F> Unpin for Live<U, F> {}

impl<U, F> Drop for Live<U, F> {
    fn drop(&mut self) {
        self.slot.close();
    }
}

impl<U, F> Stream for Live<U, F> {
    type Item = Result<Part<U, F>>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(body) = &mut this.body {
            if let Some(stop) = &mut this.stop
                && let Poll::Ready(reason) = stop.poll(context)
            {
                this.body = None;
                this.slot.close();
                return Poll::Ready(Some(Err(cancelled(&reason))));
            }
            this.slot.look(context.waker());
            if let Poll::Ready(end) = body.as_mut().poll(context) {
                this.body = None;
                this.end = Some(end);
            }
            let update = this.slot.take(context.waker());
            if this.body.is_none() {
                this.slot.close();
            }
            if let Some(update) = update {
                return Poll::Ready(Some(Ok(Part::Update(update))));
            }
            if this.body.is_some() {
                return Poll::Pending;
            }
        }
        Poll::Ready(this.end.take().map(|end| end.map(Part::Final)))
    }
}
