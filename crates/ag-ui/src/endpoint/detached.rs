//! Runs that do not need their reader.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::future::poll_fn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use http::StatusCode;
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until, timeout};
use tracing::Instrument as _;

use super::frames::{Encoder, Frame};
use super::{Frames, Refusal};
use crate::run::EventStream;

/// How many events wait for a slow reader.
const QUEUE: usize = 16;
/// A full queue waits so long for a reader that never came.
const START: Duration = Duration::from_secs(1);
/// A full queue waits so long for a reader that has stopped to read. Its connection can look good for hours.
const STALL: Duration = Duration::from_mins(1);

/// The detached runs of one endpoint.
pub(super) struct DetachedRuns {
    max: usize,
    /// The most runs of one scope. Without it one person can take all places.
    max_per_scope: usize,
    timeout: Duration,
    active: Arc<Mutex<Active>>,
}

#[derive(Default)]
struct Active {
    count: usize,
    scopes: HashMap<Option<String>, InScope>,
}

/// The runs of one scope. A run without a thread counts too.
#[derive(Default)]
struct InScope {
    count: usize,
    threads: HashSet<String>,
}

impl fmt::Debug for DetachedRuns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DetachedRuns")
            .field("max", &self.max)
            .field("max_per_scope", &self.max_per_scope)
            .field("timeout", &self.timeout)
            .field("active", &lock(&self.active).count)
            .finish()
    }
}

fn lock(active: &Mutex<Active>) -> MutexGuard<'_, Active> {
    active.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place of one run. It is free again when this value is gone, also after a panic.
pub(super) struct Slot {
    active: Arc<Mutex<Active>>,
    scope: Option<String>,
    thread: Option<String>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut active = lock(&self.active);
        active.count = active.count.saturating_sub(1);
        let Some(own) = active.scopes.get_mut(&self.scope) else {
            return;
        };
        own.count = own.count.saturating_sub(1);
        if let Some(thread) = &self.thread {
            own.threads.remove(thread);
        }
        if own.count == 0 {
            active.scopes.remove(&self.scope);
        }
    }
}

impl DetachedRuns {
    pub(super) fn new(max: usize, max_per_scope: usize, timeout: Duration) -> Self {
        Self {
            max,
            max_per_scope,
            timeout,
            active: Arc::default(),
        }
    }

    /// A place for a run. A thread has one run at a time: a second one would write over its conversation.
    pub(super) fn admit(
        &self,
        scope: Option<String>,
        thread: Option<String>,
    ) -> Result<Slot, Refusal> {
        let mut active = lock(&self.active);
        let own = active.scopes.get(&scope);
        let is_busy = |own: &InScope| thread.as_ref().is_some_and(|it| own.threads.contains(it));
        if own.is_some_and(is_busy) {
            let text = "An AG-UI run is already active for this scoped thread.";
            return Err(Refusal::new(StatusCode::CONFLICT, text));
        }
        if active.count >= self.max {
            let text = "AG-UI detached run capacity is exhausted.";
            return Err(Refusal::new(StatusCode::SERVICE_UNAVAILABLE, text));
        }
        if own.is_some_and(|own| own.count >= self.max_per_scope) {
            let text = "Too many AG-UI detached runs of this caller work at the same time.";
            return Err(Refusal::new(StatusCode::TOO_MANY_REQUESTS, text));
        }
        active.count += 1;
        let own = active.scopes.entry(scope.clone()).or_default();
        own.count += 1;
        own.threads.extend(thread.clone());
        drop(active);
        Ok(Slot {
            active: Arc::clone(&self.active),
            scope,
            thread,
        })
    }

    /// Starts the run in a task of its own.
    pub(super) fn start(&self, slot: Slot, events: EventStream) -> Frames {
        let (sender, frames) = mpsc::channel(QUEUE);
        let is_read = Arc::new(AtomicBool::new(false));
        let reader = Reader {
            sender: Some(sender),
            is_read: Arc::clone(&is_read),
        };
        let run = produce(slot, Encoder::new(events), reader, self.timeout);
        tokio::spawn(run.in_current_span());
        Frames::detached(frames, is_read)
    }
}

/// The side of the run that writes to the reader.
struct Reader {
    sender: Option<mpsc::Sender<Bytes>>,
    is_read: Arc<AtomicBool>,
}

impl Reader {
    /// Waits until the reader is gone. Without a reader it is gone already.
    async fn gone(&self) {
        if let Some(sender) = &self.sender {
            sender.closed().await;
        }
    }

    /// Gives the reader an event. A reader that takes nothing for a long time counts as gone.
    async fn send(&mut self, bytes: Bytes) {
        let Some(sender) = &self.sender else {
            return;
        };
        let patience = if self.is_read.load(Ordering::Relaxed) {
            STALL
        } else {
            START
        };
        if !matches!(timeout(patience, sender.send(bytes)).await, Ok(Ok(()))) {
            self.sender = None;
        }
    }
}

async fn produce(slot: Slot, mut events: Encoder, mut reader: Reader, limit: Duration) {
    // The last event waits until the thread is free. A client that answers it at once must not get "already active".
    let mut last: Vec<Bytes> = Vec::new();
    let mut end = None;
    loop {
        if reader.sender.is_none() && end.is_none() {
            // A limit that is too far away for the clock is no limit.
            end = Some(Instant::now().checked_add(limit));
        }
        let next = poll_fn(|cx| events.poll_next(cx));
        let next = tokio::select! {
            next = next => next,
            () = reader.gone(), if reader.sender.is_some() => {
                reader.sender = None;
                continue;
            }
            () = until(end.flatten()) => {
                tracing::error!("a detached AG-UI run worked too long after its reader was gone; it is stopped");
                return;
            }
        };
        match next {
            Some(Frame { bytes, is_last }) if is_last || !last.is_empty() => last.push(bytes),
            Some(Frame { bytes, .. }) => reader.send(bytes).await,
            None => break,
        }
    }
    drop(events);
    drop(slot);
    for bytes in last {
        reader.send(bytes).await;
    }
}

async fn until(end: Option<Instant>) {
    match end {
        Some(end) => sleep_until(end).await,
        None => std::future::pending().await,
    }
}
