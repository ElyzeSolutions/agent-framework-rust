//! Reads the log of this crate.

use std::fmt::{Debug, Write as _};
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::DefaultGuard;
use tracing::{Dispatch, Event, Level, Metadata, Subscriber};

type Lines = Arc<Mutex<Vec<(Level, String)>>>;

/// The log lines of this thread until it is dropped. A test with the default runtime of Tokio does all its work on one thread.
pub struct Logs {
    lines: Lines,
    _guard: DefaultGuard,
    /// With only one reader, `tracing` asks the thread that logs a line first, and another test can have none: then the line is off
    /// for everybody.
    _second: Dispatch,
}

impl Logs {
    pub fn start() -> Self {
        let lines = Lines::default();
        let second = Dispatch::new(Catch(Arc::default()));
        let guard = tracing::subscriber::set_default(Catch(Arc::clone(&lines)));
        Self {
            lines,
            _guard: guard,
            _second: second,
        }
    }

    /// The level and the text of each line.
    pub fn lines(&self) -> Vec<(Level, String)> {
        self.lines.lock().unwrap().clone()
    }
}

struct Catch(Lines);

impl Subscriber for Catch {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("agent_framework")
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut line = Line(String::new());
        event.record(&mut line);
        let level = *event.metadata().level();
        self.0.lock().unwrap().push((level, line.0));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, _: &Field, value: &dyn Debug) {
        write!(self.0, "{value:?} ").unwrap();
    }
}
