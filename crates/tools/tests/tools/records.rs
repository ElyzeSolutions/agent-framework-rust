//! Catches log lines with their fields.

use std::collections::BTreeMap;
use std::fmt::Debug;
use std::sync::{Arc, Mutex};

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::DefaultGuard;
use tracing::{Dispatch, Event, Metadata, Subscriber};

/// The fields of one line. `message` is its text, `target` where it comes from and `level` how bad it is.
pub type Line = BTreeMap<String, String>;

/// All lines of this thread until the end of the test. A test with it must run on one thread.
pub struct Records {
    lines: Arc<Mutex<Vec<Line>>>,
    _guard: DefaultGuard,
    /// With only one subscriber, `tracing` asks the thread that logs first, and other tests have none: then the line is off for everybody.
    _second: Dispatch,
}

impl Records {
    pub fn start() -> Self {
        let second = Dispatch::new(Catch(Arc::default()));
        let lines = Arc::new(Mutex::new(Vec::new()));
        let guard = tracing::subscriber::set_default(Catch(Arc::clone(&lines)));
        Self {
            lines,
            _guard: guard,
            _second: second,
        }
    }

    pub fn all(&self) -> Vec<Line> {
        self.lines.lock().unwrap().clone()
    }

    /// The lines of the shell with this text.
    pub fn of(&self, message: &str) -> Vec<Line> {
        let mut lines = self.all();
        lines.retain(|line| {
            line["target"] == "agent_framework.tools.shell" && line["message"] == message
        });
        lines
    }

    /// The only execution.
    pub fn execution(&self) -> Line {
        let mut lines = self.of("shell.execution");
        assert_eq!(lines.len(), 1);
        lines.remove(0)
    }

    pub fn has_text(&self, text: &str) -> bool {
        self.all().iter().any(|line| line["message"].contains(text))
    }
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
        let mut line = Fields(Line::new());
        line.add("target", &event.metadata().target());
        line.add("level", event.metadata().level());
        event.record(&mut line);
        self.0.lock().unwrap().push(line.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

struct Fields(Line);

impl Fields {
    fn add(&mut self, name: &str, value: &impl ToString) {
        self.0.insert(name.to_owned(), value.to_string());
    }
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        self.add(field.name(), &value);
    }

    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        self.add(field.name(), &format!("{value:?}"));
    }
}
