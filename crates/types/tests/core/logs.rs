//! Catches the log lines of a block.

use std::fmt::{Debug, Write};
use std::sync::{Arc, Mutex, OnceLock};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Metadata, Subscriber};

/// Runs `work` and returns its value with one text for each log line: the level, then the message and its fields.
pub fn logs_of<T>(work: impl FnOnce() -> T) -> (T, Vec<String>) {
    keep_two_subscribers();
    let lines = Arc::new(Mutex::new(Vec::new()));
    let value = tracing::subscriber::with_default(Catch(Arc::clone(&lines)), work);
    let lines = lines.lock().unwrap().clone();
    (value, lines)
}

/// Keeps one more subscriber alive, for all tests of the program.
///
/// With only one, `tracing` asks the thread that logs a line for the first time if somebody wants it. When that thread is another test,
/// without a subscriber, the line is off for this test too.
fn keep_two_subscribers() {
    static OTHER: OnceLock<Dispatch> = OnceLock::new();
    OTHER.get_or_init(|| Dispatch::new(Catch(Arc::default())));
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
