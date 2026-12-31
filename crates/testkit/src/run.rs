//! What stands around a run in a test.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use agent_framework_core::types::{Error, Message, Result};
use agent_framework_core::{BoxFuture, Clock, MessageSource, RunEvent, RunObserver, Verdict};

type StopRule = Box<dyn Fn(&RunEvent) -> Option<Error> + Send + Sync>;

/// Remembers the events of a run, and can stop the run. All copies are the same observer.
#[derive(Clone, Default)]
pub struct Events {
    seen: Arc<Mutex<Vec<RunEvent>>>,
    stop: Option<Arc<StopRule>>,
}

impl Events {
    /// An observer that lets each run go on.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Stops the run at the first event for which `rule` gives an error.
    #[must_use]
    pub fn stop_when(
        mut self,
        rule: impl Fn(&RunEvent) -> Option<Error> + Send + Sync + 'static,
    ) -> Self {
        self.stop = Some(Arc::new(Box::new(rule)));
        self
    }

    /// All events so far.
    #[must_use]
    pub fn all(&self) -> Vec<RunEvent> {
        lock(&self.seen).clone()
    }

    /// Short names of all events so far, for example `tool started` or `tool ended: Completed`.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.all().iter().map(name).collect()
    }
}

fn name(event: &RunEvent) -> String {
    match event {
        RunEvent::ModelCallStarted { purpose, .. } => format!("model started: {purpose:?}"),
        RunEvent::ModelCallEnded { calls, .. } => format!("model ended: {} calls", calls.len()),
        RunEvent::ToolStarted { name, .. } => format!("tool started: {name}"),
        RunEvent::ToolEnded { status, .. } => format!("tool ended: {status:?}"),
        RunEvent::MessagesTaken { ids, .. } => format!("messages taken: {}", ids.join(" ")),
        RunEvent::Waiting { .. } => "waiting".to_owned(),
        RunEvent::CompactionStarted { strategy, .. } => format!("compaction started: {strategy}"),
        RunEvent::CompactionEnded { before, after, .. } if after < before => {
            "compaction ended: smaller".to_owned()
        }
        RunEvent::CompactionEnded { .. } => "compaction ended".to_owned(),
        RunEvent::SessionChanged => "session changed".to_owned(),
        other => format!("{other:?}"),
    }
}

impl RunObserver for Events {
    fn event<'a>(&'a self, event: &'a RunEvent) -> BoxFuture<'a, Verdict> {
        Box::pin(async move {
            lock(&self.seen).push(event.clone());
            let error = self.stop.as_ref().and_then(|rule| rule(event));
            error.map_or(Verdict::Continue, Verdict::Stop)
        })
    }
}

#[derive(Default)]
struct Letters {
    waiting: Vec<(String, Message)>,
    /// They arrive after the run read the inbox and before it closes the inbox.
    late: Vec<(String, Message)>,
    acknowledged: Vec<String>,
    is_closed: bool,
}

/// Messages that arrive while a run works. All copies are the same inbox.
#[derive(Clone, Default)]
pub struct Inbox(Arc<Mutex<Letters>>);

impl Inbox {
    /// An empty inbox.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// A message arrives now.
    pub fn put(&self, id: impl Into<String>, message: Message) {
        lock(&self.0).waiting.push((id.into(), message));
    }

    /// A message arrives when the run wants to close the inbox.
    pub fn put_at_close(&self, id: impl Into<String>, message: Message) {
        lock(&self.0).late.push((id.into(), message));
    }

    /// The ids that the run acknowledged, in their order.
    #[must_use]
    pub fn acknowledged(&self) -> Vec<String> {
        lock(&self.0).acknowledged.clone()
    }

    /// How many messages wait.
    #[must_use]
    pub fn waiting(&self) -> usize {
        lock(&self.0).waiting.len()
    }

    /// True when a run closed the inbox.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        lock(&self.0).is_closed
    }
}

impl MessageSource for Inbox {
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>> {
        Box::pin(async { Ok(lock(&self.0).waiting.clone()) })
    }

    fn acknowledge<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<()>> {
        Box::pin(async move {
            let mut letters = lock(&self.0);
            letters.waiting.retain(|(id, _)| !ids.contains(id));
            letters.acknowledged.extend_from_slice(ids);
            Ok(())
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(async {
            let mut letters = lock(&self.0);
            let late = std::mem::take(&mut letters.late);
            letters.waiting.extend(late);
            letters.is_closed = letters.waiting.is_empty();
            Ok(letters.is_closed)
        })
    }
}

/// A clock that moves only when the test moves it. All copies are the same clock.
#[derive(Clone)]
pub struct ManualClock {
    start: (Instant, SystemTime),
    passed: Arc<Mutex<Duration>>,
}

impl ManualClock {
    /// A clock that stands still.
    #[must_use]
    pub fn new() -> Self {
        Self {
            start: (Instant::now(), SystemTime::now()),
            passed: Arc::default(),
        }
    }

    /// Moves the clock.
    pub fn advance(&self, time: Duration) {
        *lock(&self.passed) += time;
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Instant {
        self.start.0 + *lock(&self.passed)
    }

    fn wall(&self) -> SystemTime {
        self.start.1 + *lock(&self.passed)
    }
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
