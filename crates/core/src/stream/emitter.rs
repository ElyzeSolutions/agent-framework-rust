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
}

struct Slot<U>(Mutex<Place<U>>);

impl<U> Slot<U> {
    fn lock(&self) -> MutexGuard<'_, Place<U>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self, reader: &Waker) -> Option<U> {
        let mut place = self.lock();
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
        }))))
    }

    /// Gives one update to the reader and waits until the reader wants more.
    pub async fn send(&self, update: U) {
        let mut update = Some(update);
        let mut number = 0;
        std::future::poll_fn(|context| {
            let mut place = self.0.lock();
            if update.is_some() && place.update.is_none() {
                place.update = update.take();
                place.sent += 1;
                number = place.sent;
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

impl<U, F> Stream for Live<U, F> {
    type Item = Result<Part<U, F>>;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        if let Some(body) = &mut this.body {
            if let Some(stop) = &mut this.stop
                && let Poll::Ready(reason) = stop.poll(context)
            {
                this.body = None;
                return Poll::Ready(Some(Err(cancelled(&reason))));
            }
            if let Poll::Ready(end) = body.as_mut().poll(context) {
                this.body = None;
                this.end = Some(end);
            }
            if let Some(update) = this.slot.take(context.waker()) {
                return Poll::Ready(Some(Ok(Part::Update(update))));
            }
            if this.body.is_some() {
                return Poll::Pending;
            }
        }
        Poll::Ready(this.end.take().map(|end| end.map(Part::Final)))
    }
}
