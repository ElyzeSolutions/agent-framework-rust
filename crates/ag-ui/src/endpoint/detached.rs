//! Runs that do not need their reader.

use std::collections::HashSet;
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

/// A scope and a thread.
type Key = (Option<String>, String);

/// The detached runs of one endpoint.
pub(super) struct DetachedRuns {
    max: usize,
    timeout: Duration,
    active: Arc<Mutex<Active>>,
}

#[derive(Default)]
struct Active {
    count: usize,
    threads: HashSet<Key>,
}

impl fmt::Debug for DetachedRuns {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DetachedRuns")
            .field("max", &self.max)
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
    key: Option<Key>,
}

impl Drop for Slot {
    fn drop(&mut self) {
        let mut active = lock(&self.active);
        active.count = active.count.saturating_sub(1);
        if let Some(key) = &self.key {
            active.threads.remove(key);
        }
    }
}

impl DetachedRuns {
    pub(super) fn new(max: usize, timeout: Duration) -> Self {
        Self {
            max,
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
        let key = thread.map(|thread| (scope, thread));
        let mut active = lock(&self.active);
        if key.as_ref().is_some_and(|key| active.threads.contains(key)) {
            let text = "An AG-UI run is already active for this scoped thread.";
            return Err(Refusal::new(StatusCode::CONFLICT, text));
        }
        if active.count >= self.max {
            let text = "AG-UI detached run capacity is exhausted.";
            return Err(Refusal::new(StatusCode::SERVICE_UNAVAILABLE, text));
        }
        active.count += 1;
        active.threads.extend(key.clone());
        drop(active);
        Ok(Slot {
            active: Arc::clone(&self.active),
            key,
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
