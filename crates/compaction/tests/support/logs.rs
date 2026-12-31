//! Catches the log lines of async work.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, LazyLock, Mutex};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Dispatch, Event, Level, Metadata, Subscriber};

/// One line of the log.
#[derive(Debug, Clone)]
pub struct Line {
    pub level: Level,
    /// The fields. The text is the field `message`.
    pub fields: BTreeMap<String, String>,
}

impl Line {
    pub fn message(&self) -> &str {
        &self.fields["message"]
    }
}

/// `tracing` keeps for each log line whether somebody reads it. With one reader only, it asks the thread that comes first to the
/// line, and that can be a test without a reader. A second reader that never goes away makes it ask all readers.
static SECOND_READER: LazyLock<Dispatch> = LazyLock::new(|| Dispatch::new(Catch(Arc::default())));

/// Runs `work` to its end and gives its value and all log lines.
pub fn logs_of<T>(work: impl Future<Output = T>) -> (T, Vec<Line>) {
    LazyLock::force(&SECOND_READER);
    let lines = Arc::new(Mutex::new(Vec::new()));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let value =
        tracing::subscriber::with_default(Catch(Arc::clone(&lines)), || runtime.block_on(work));
    let lines = lines.lock().unwrap().clone();
    (value, lines)
}

/// The lines of one level.
pub fn at(lines: &[Line], level: Level) -> Vec<&Line> {
    lines.iter().filter(|line| line.level == level).collect()
}

struct Catch(Arc<Mutex<Vec<Line>>>);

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
        let mut fields = Fields::default();
        event.record(&mut fields);
        let line = Line {
            level: *event.metadata().level(),
            fields: fields.0,
        };
        self.0.lock().unwrap().push(line);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[derive(Default)]
struct Fields(BTreeMap<String, String>);

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().to_owned(), value.to_owned());
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.0.insert(field.name().to_owned(), format!("{value:?}"));
    }
}
