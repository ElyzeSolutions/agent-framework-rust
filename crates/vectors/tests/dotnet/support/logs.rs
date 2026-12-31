//! Keeps the logs and the spans of one thread.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};

use tracing::field::{Field, Visit};
use tracing::level_filters::LevelFilter;
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::{DefaultGuard, Interest, set_default};
use tracing::{Dispatch, Event, Level, Metadata, Subscriber};

#[derive(Debug, Clone)]
pub struct Entry {
    pub level: Level,
    pub is_span: bool,
    pub fields: BTreeMap<String, String>,
}

impl Entry {
    /// The value of a field. Empty when nobody recorded it.
    pub fn get(&self, name: &str) -> &str {
        self.fields.get(name).map_or("", String::as_str)
    }
}

impl Visit for Entry {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.fields
            .insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.fields
            .insert(field.name().to_owned(), format!("{value:?}"));
    }
}

/// With only one reader, `tracing` asks the thread that logs a line first, and that can be a test without a reader. Then the line is off
/// for everybody. A second reader that never goes away makes it ask all readers.
static SECOND_READER: LazyLock<Dispatch> = LazyLock::new(|| {
    Dispatch::new(Logs {
        level: Level::TRACE,
        entries: Arc::default(),
    })
});

#[derive(Clone)]
pub struct Logs {
    level: Level,
    entries: Arc<Mutex<Vec<Entry>>>,
}

impl Logs {
    /// Keeps what this thread logs, until the guard goes away.
    pub fn start(level: Level) -> (Self, DefaultGuard) {
        LazyLock::force(&SECOND_READER);
        let logs = Self {
            level,
            entries: Arc::default(),
        };
        let guard = set_default(logs.clone());
        (logs, guard)
    }

    fn entries(&self) -> MutexGuard<'_, Vec<Entry>> {
        self.entries.lock().unwrap()
    }

    pub fn events(&self) -> Vec<Entry> {
        let entries = self.entries();
        entries.iter().filter(|one| !one.is_span).cloned().collect()
    }

    pub fn spans(&self) -> Vec<Entry> {
        let entries = self.entries();
        entries.iter().filter(|one| one.is_span).cloned().collect()
    }

    fn add(&self, metadata: &Metadata<'_>, record: impl FnOnce(&mut Entry)) -> usize {
        let mut entry = Entry {
            level: *metadata.level(),
            is_span: metadata.is_span(),
            fields: BTreeMap::new(),
        };
        record(&mut entry);
        let mut entries = self.entries();
        entries.push(entry);
        entries.len()
    }
}

impl Subscriber for Logs {
    /// Other tests run at the same time with other levels, so nobody may remember the answer.
    fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
        Interest::sometimes()
    }

    fn max_level_hint(&self) -> Option<LevelFilter> {
        Some(LevelFilter::TRACE)
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() <= self.level && metadata.target().starts_with("agent_framework")
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let number = self.add(attributes.metadata(), |entry| attributes.record(entry));
        Id::from_u64(number as u64)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let index = usize::try_from(span.into_u64()).unwrap() - 1;
        values.record(&mut self.entries()[index]);
    }

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        self.add(event.metadata(), |entry| event.record(entry));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}
