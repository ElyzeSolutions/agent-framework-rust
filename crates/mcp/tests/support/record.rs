//! Records spans and log lines.

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};
use std::sync::{Arc, Mutex, OnceLock};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::DefaultGuard;
use tracing::{Dispatch, Event, Level, Metadata, Subscriber};

#[derive(Debug, Clone, Default)]
pub struct SpanRecord {
    pub fields: BTreeMap<String, String>,
    pub is_closed: bool,
}

impl SpanRecord {
    pub fn get(&self, field: &str) -> Option<&str> {
        self.fields.get(field).map(String::as_str)
    }

    /// The name for OpenTelemetry.
    pub fn name(&self) -> &str {
        self.get("otel.name").unwrap_or_default()
    }
}

#[derive(Debug, Clone)]
pub struct Line {
    pub level: Level,
    /// All fields in one text, with the message first.
    pub text: String,
}

#[derive(Default)]
struct Notes {
    spans: Vec<SpanRecord>,
    lines: Vec<Line>,
    /// Also what the libraries write.
    has_libraries: bool,
}

/// What this thread wrote since [`Recorder::start`].
#[derive(Clone, Default)]
pub struct Recorder(Arc<Mutex<Notes>>);

impl Recorder {
    /// Records everything on this thread until the guard is dropped.
    pub fn start() -> (Self, DefaultGuard) {
        // With only one subscriber, `tracing` asks the thread that logs a line for the first time if somebody wants it. When that
        // thread is another test, without a subscriber, the line is off for this test too.
        static OTHER: OnceLock<Dispatch> = OnceLock::new();
        OTHER.get_or_init(|| Dispatch::new(Self::default()));
        let recorder = Self::default();
        let guard = tracing::subscriber::set_default(recorder.clone());
        (recorder, guard)
    }

    /// The same, with the log lines of the libraries.
    pub fn start_with_libraries() -> (Self, DefaultGuard) {
        let (recorder, guard) = Self::start();
        recorder.0.lock().unwrap().has_libraries = true;
        // What is off or on was decided before.
        tracing::callsite::rebuild_interest_cache();
        (recorder, guard)
    }

    pub fn spans(&self) -> Vec<SpanRecord> {
        self.0.lock().unwrap().spans.clone()
    }

    /// The spans with this name.
    pub fn named(&self, name: &str) -> Vec<SpanRecord> {
        let spans = self.spans().into_iter();
        spans.filter(|span| span.name() == name).collect()
    }

    pub fn one(&self, name: &str) -> SpanRecord {
        let mut spans = self.named(name);
        assert_eq!(spans.len(), 1, "{name}: {spans:?}");
        spans.remove(0)
    }

    pub fn lines(&self, level: Level) -> Vec<String> {
        let notes = self.0.lock().unwrap();
        let lines = notes.lines.iter().filter(|line| line.level == level);
        lines.map(|line| line.text.clone()).collect()
    }

    pub fn warnings(&self) -> Vec<String> {
        self.lines(Level::WARN)
    }

    /// Everything as one text, to look for a secret.
    pub fn everything(&self) -> String {
        let notes = self.0.lock().unwrap();
        format!("{:?} {:?}", notes.spans, notes.lines)
    }
}

struct Fields<'a>(&'a mut BTreeMap<String, String>);

impl Visit for Fields<'_> {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }
}

impl Subscriber for Recorder {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        self.0.lock().unwrap().has_libraries || metadata.target().starts_with("agent_framework")
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let mut span = SpanRecord::default();
        attributes.record(&mut Fields(&mut span.fields));
        let mut notes = self.0.lock().unwrap();
        notes.spans.push(span);
        Id::from_u64(u64::try_from(notes.spans.len()).unwrap())
    }

    fn record(&self, id: &Id, values: &Record<'_>) {
        let index = usize::try_from(id.into_u64()).unwrap() - 1;
        let mut notes = self.0.lock().unwrap();
        values.record(&mut Fields(&mut notes.spans[index].fields));
    }

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = BTreeMap::new();
        event.record(&mut Fields(&mut fields));
        let mut text = fields.remove("message").unwrap_or_default();
        for (name, value) in fields {
            write!(text, " {name}={value}").unwrap();
        }
        let level = *event.metadata().level();
        self.0.lock().unwrap().lines.push(Line { level, text });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}

    fn try_close(&self, id: Id) -> bool {
        let index = usize::try_from(id.into_u64()).unwrap() - 1;
        self.0.lock().unwrap().spans[index].is_closed = true;
        true
    }
}
