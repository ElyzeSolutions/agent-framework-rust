//! Stops a run in order.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use agent_framework_types::{Error, Result};

use crate::stream::or_stopped;

/// The reason of a stream that its reader closed.
const CLOSED: &str = "closed by the reader";

/// Why somebody stopped a run. The program chooses the text.
#[derive(Debug, Clone)]
pub struct StopReason {
    text: Arc<str>,
    error: Option<Error>,
}

impl StopReason {
    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The reader of a stream closed it. That is a normal end: the reader had enough.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.error.is_none() && *self.text == *CLOSED
    }

    pub(crate) fn closed() -> Self {
        CLOSED.into()
    }

    /// The error that stopped the work, for example of a layer around a stream. There is none when a person or a program stopped it.
    #[must_use]
    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }
}

impl PartialEq for StopReason {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Eq for StopReason {}

impl From<&str> for StopReason {
    fn from(text: &str) -> Self {
        Self {
            text: text.into(),
            error: None,
        }
    }
}

impl From<&Error> for StopReason {
    fn from(error: &Error) -> Self {
        Self {
            text: error.message().into(),
            error: Some(error.clone()),
        }
    }
}

/// Stops a run in order. All copies are the same token.
///
/// To drop a stream is the fast way: nothing runs any more. A token is the way in order: the request and the tools end at their next
/// wait, watchers of the stream see the end, results that are finished stay, and the caller gets an error of the kind `Cancelled`.
#[derive(Clone, Default)]
pub struct StopToken(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    reason: Option<StopReason>,
    /// One waker for each place that waits now.
    waiting: BTreeMap<u64, Waker>,
    /// How many places waited so far.
    places: u64,
}

impl StopToken {
    /// A token that nobody stopped.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks for the stop. The first reason stays.
    pub fn stop(&self, reason: impl Into<StopReason>) {
        let mut state = self.lock();
        if state.reason.is_some() {
            return;
        }
        state.reason = Some(reason.into());
        let waiting = std::mem::take(&mut state.waiting);
        drop(state);
        waiting.into_values().for_each(Waker::wake);
    }

    /// The reason, when somebody asked for the stop.
    #[must_use]
    pub fn reason(&self) -> Option<StopReason> {
        self.lock().reason.clone()
    }

    /// True when somebody asked for the stop.
    #[must_use]
    pub fn is_stopped(&self) -> bool {
        self.lock().reason.is_some()
    }

    /// Waits for the stop.
    pub async fn stopped(&self) -> StopReason {
        let mut wait = self.wait();
        std::future::poll_fn(|context| wait.poll(context)).await
    }

    /// Waits for the work or for the stop, whichever comes first. The work runs at least to its first wait.
    ///
    /// # Errors
    ///
    /// The error of the work. After a stop it has the kind `Cancelled` and the detail [`StopReason`].
    pub async fn guard<T>(&self, work: impl Future<Output = Result<T>>) -> Result<T> {
        or_stopped(work, self).await
    }

    /// A place that waits for the stop.
    pub(crate) fn wait(&self) -> StopWait {
        StopWait {
            token: self.clone(),
            place: None,
        }
    }
}

/// One place that waits for the stop. When it is dropped, the token forgets its waker: a token can live as long as the program, and
/// a waker keeps its whole task in memory.
pub(crate) struct StopWait {
    token: StopToken,
    place: Option<u64>,
}

impl StopWait {
    /// Asks once. If nobody stopped the run, the task is woken when somebody does.
    pub(crate) fn poll(&mut self, context: &mut Context<'_>) -> Poll<StopReason> {
        let mut state = self.token.lock();
        if let Some(reason) = &state.reason {
            return Poll::Ready(reason.clone());
        }
        let place = *self.place.get_or_insert_with(|| {
            state.places += 1;
            state.places
        });
        let known = state.waiting.get(&place);
        if known.is_some_and(|waker| waker.will_wake(context.waker())) {
            return Poll::Pending;
        }
        let old = state.waiting.insert(place, context.waker().clone());
        // The last waker of a task can drop its work, and that work can use this token.
        drop(state);
        drop(old);
        Poll::Pending
    }
}

impl Drop for StopWait {
    fn drop(&mut self) {
        if let Some(place) = self.place {
            let waker = self.token.lock().waiting.remove(&place);
            // The lock is free again here.
            drop(waker);
        }
    }
}

impl std::fmt::Debug for StopToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StopToken").field(&self.reason()).finish()
    }
}
