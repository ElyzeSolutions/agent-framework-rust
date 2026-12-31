//! Catches the log lines of a block, or of a future.

use std::fmt::{Debug, Write};
use std::sync::{Arc, LazyLock, Mutex};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Metadata, Subscriber};

/// Lives until the end of all tests. Without it, a place that logs first in a test without a reader can stay silent for all tests
/// that run at the same time.
static KEEP: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(Catch(Arc::default())));

/// Runs `work` and returns its value with one text for each log line: the level, then the message and its fields.
pub fn logs_of<T>(work: impl FnOnce() -> T) -> (T, Vec<String>) {
    LazyLock::force(&KEEP);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let value = tracing::subscriber::with_default(Catch(Arc::clone(&lines)), work);
    let lines = lines.lock().unwrap().clone();
    (value, lines)
}

struct Catch(Arc<Mutex<Vec<String>>>);

impl Subscriber for Catch {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut line = Line(event.metadata().level().to_string());
        event.record(&mut line);
        self.0.lock().unwrap().push(line.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, _: &Field, value: &dyn Debug) {
        write!(self.0, " {value:?}").unwrap();
    }
}

/// Like [`logs_of`], for a future.
pub async fn logs_during<T>(work: impl Future<Output = T>) -> (T, Vec<String>) {
    LazyLock::force(&KEEP);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let catch = Catch(Arc::clone(&lines));
    let value = tracing::instrument::WithSubscriber::with_subscriber(work, catch).await;
    let lines = lines.lock().unwrap().clone();
    (value, lines)
}
