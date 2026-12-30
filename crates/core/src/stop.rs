//! Stops a run in order.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

/// Why somebody stopped a run. The program chooses the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopReason(Arc<str>);

impl StopReason {
    /// The text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for StopReason {
    fn from(text: &str) -> Self {
        Self(text.into())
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
    waiting: Vec<Waker>,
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
        waiting.into_iter().for_each(Waker::wake);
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
        std::future::poll_fn(|context| self.poll_stopped(context)).await
    }

    /// Asks once. If nobody stopped the run, the task is woken when somebody does.
    pub fn poll_stopped(&self, context: &mut Context<'_>) -> Poll<StopReason> {
        let mut state = self.lock();
        if let Some(reason) = &state.reason {
            return Poll::Ready(reason.clone());
        }
        if !state
            .waiting
            .iter()
            .any(|waker| waker.will_wake(context.waker()))
        {
            state.waiting.push(context.waker().clone());
        }
        Poll::Pending
    }
}

impl std::fmt::Debug for StopToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("StopToken").field(&self.reason()).finish()
    }
}
