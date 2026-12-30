//! Catches the log lines of async work.

use std::sync::{Arc, Mutex};

use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// Runs the work and counts its warnings.
pub fn warnings_of<T>(work: impl Future<Output = T>) -> (T, usize) {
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
