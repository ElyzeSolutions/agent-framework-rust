//! The events of an answer that goes on without a reader.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;

/// Keeps the events of one answer. Each reader starts where it wants and waits for new ones. A clone is the same journal.
///
/// The writer never waits. When the events are larger than the limit, the oldest ones go away, and a reader that is so far behind gets
/// [`Missed`].
#[derive(Debug)]
pub struct Journal<T>(Arc<Inner<T>>);

#[derive(Debug)]
struct Inner<T> {
    limit: usize,
    lines: Mutex<Lines<T>>,
    changes: watch::Sender<()>,
}

#[derive(Debug)]
struct Lines<T> {
    events: VecDeque<(T, usize)>,
    /// The number of the first event that is still here.
    first: u64,
    size: usize,
    has_ended: bool,
}

/// The events that a reader wants are not here any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Missed;

impl<T> Clone for Journal<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: Clone> Journal<T> {
    /// An empty journal that keeps events up to this size.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        let lines = Lines {
            events: VecDeque::new(),
            first: 0,
            size: 0,
            has_ended: false,
        };
        Self(Arc::new(Inner {
            limit,
            lines: Mutex::new(lines),
            changes: watch::Sender::new(()),
        }))
    }

    fn lines(&self) -> MutexGuard<'_, Lines<T>> {
        self.0.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes an event of this size. After the end it does nothing.
    pub fn write(&self, event: T, size: usize) {
        let mut lines = self.lines();
        if lines.has_ended {
            return;
        }
        lines.size = lines.size.saturating_add(size);
        lines.events.push_back((event, size));
        // The newest one stays, also when it is larger than the limit.
        while lines.size > self.0.limit && lines.events.len() > 1 {
            if let Some((_, size)) = lines.events.pop_front() {
                lines.size = lines.size.saturating_sub(size);
                lines.first += 1;
            }
        }
        drop(lines);
        self.0.changes.send_replace(());
    }

    /// No more events come.
    pub fn end(&self) {
        self.lines().has_ended = true;
        self.0.changes.send_replace(());
    }

    /// The size of the events that are still here.
    #[must_use]
    pub fn size(&self) -> usize {
        self.lines().size
    }

    /// True after the end.
    #[must_use]
    pub fn has_ended(&self) -> bool {
        self.lines().has_ended
    }

    /// Reads from the event with this number on. The first event has the number 0.
    #[must_use]
    pub fn read(&self, from: u64) -> JournalReader<T> {
        JournalReader {
            changes: self.0.changes.subscribe(),
            journal: self.clone(),
            next: from,
        }
    }
}

/// One reader of a [`Journal`].
#[derive(Debug)]
pub struct JournalReader<T> {
    journal: Journal<T>,
    changes: watch::Receiver<()>,
    next: u64,
}

impl<T: Clone> JournalReader<T> {
    /// The next event, or none at the end. A dropped wait loses nothing.
    ///
    /// # Errors
    ///
    /// The event is not here any more. The next call goes on with the oldest one that is here.
    pub async fn next(&mut self) -> Result<Option<T>, Missed> {
        loop {
            self.changes.mark_unchanged();
            {
                let lines = self.journal.lines();
                if self.next < lines.first {
                    self.next = lines.first;
                    return Err(Missed);
                }
                let at = usize::try_from(self.next - lines.first).unwrap_or(usize::MAX);
                if let Some((event, _)) = lines.events.get(at) {
                    self.next += 1;
                    return Ok(Some(event.clone()));
                }
                if lines.has_ended {
                    return Ok(None);
                }
            }
            // The journal has the other side, so this waits for a change.
            if self.changes.changed().await.is_err() {
                return Ok(None);
            }
        }
    }
}
