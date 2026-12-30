//! Catches the log lines of async work.

use std::sync::{Arc, Mutex, OnceLock};

use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Level, Metadata, Subscriber};

/// Runs the work and counts its warnings.
pub fn warnings_of<T>(work: impl Future<Output = T>) -> (T, usize) {
    keep_two_subscribers();
    let levels = Arc::new(Mutex::new(Vec::new()));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let value =
        tracing::subscriber::with_default(Catch(Arc::clone(&levels)), || runtime.block_on(work));
    let levels = levels.lock().unwrap();
    let count = levels.iter().filter(|level| **level == Level::WARN).count();
    (value, count)
}

/// Keeps one more subscriber alive, for all tests of the program.
///
/// With only one, `tracing` asks the thread that logs a line for the first time if somebody wants it. When that thread is another test,
/// without a subscriber, the line is off for this test too.
fn keep_two_subscribers() {
    static OTHER: OnceLock<Dispatch> = OnceLock::new();
    OTHER.get_or_init(|| Dispatch::new(Catch(Arc::default())));
}

struct Catch(Arc<Mutex<Vec<Level>>>);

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
        self.0.lock().unwrap().push(*event.metadata().level());
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
