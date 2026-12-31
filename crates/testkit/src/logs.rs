//! Reads the log of the code under test.

use std::cell::RefCell;
use std::fmt::{Debug, Write as _};
use std::marker::PhantomData;
use std::rc::Rc;
use std::sync::Once;

use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

thread_local! {
    static LINES: RefCell<Option<Vec<(Level, String)>>> = const { RefCell::new(None) };
}

/// The log lines of this thread, from its start until it is dropped.
pub struct Logs(PhantomData<Rc<()>>);

impl Logs {
    /// Starts to read. A test with the default runtime of Tokio does all its work on one thread.
    #[must_use]
    pub fn start() -> Self {
        listen();
        LINES.set(Some(Vec::new()));
        Self(PhantomData)
    }

    /// The texts of all warnings so far, with their fields.
    #[must_use]
    pub fn warnings(&self) -> Vec<String> {
        LINES.with_borrow(|lines| {
            let lines = lines.iter().flatten();
            let warnings = lines.filter(|(level, _)| *level == Level::WARN);
            warnings.map(|(_, text)| text.clone()).collect()
        })
    }

    /// All texts so far, with their fields. For the check that something is not in the log.
    #[must_use]
    pub fn texts(&self) -> Vec<String> {
        LINES.with_borrow(|lines| {
            let lines = lines.iter().flatten();
            lines.map(|(_, text)| text.clone()).collect()
        })
    }
}

impl Drop for Logs {
    fn drop(&mut self) {
        LINES.set(None);
    }
}

/// Makes one reader for all threads. `tracing` remembers for each place in the code whether somebody reads it. So the reader must be
/// there before the first test runs the code, also when that test does not read the log.
pub(crate) fn listen() {
    static START: Once = Once::new();
    START.call_once(|| {
        // Another reader of the test program can be there already. Then `Logs` stays empty.
        let _ = tracing::subscriber::set_global_default(Reader);
    });
}

struct Reader;

impl Subscriber for Reader {
    fn enabled(&self, _metadata: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _span: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _span: &Id, _values: &Record<'_>) {}

    fn record_follows_from(&self, _span: &Id, _follows: &Id) {}

    fn event(&self, event: &Event<'_>) {
        LINES.with_borrow_mut(|lines| {
            if let Some(lines) = lines {
                let mut line = Line::default();
                event.record(&mut line);
                let text = line.message + &line.fields;
                lines.push((*event.metadata().level(), text));
            }
        });
    }

    fn enter(&self, _span: &Id) {}

    fn exit(&self, _span: &Id) {}
}

#[derive(Default)]
struct Line {
    message: String,
    fields: String,
}

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        if field.name() == "message" {
            self.message = format!("{value:?}");
        } else {
            // A `String` never refuses a text.
            let _ = write!(self.fields, " {}={value:?}", field.name());
        }
    }
}
