//! How far a call of a tool is, as the server says it.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::Progress;
use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// The most characters of the text of a server in one notice.
const MAX_MESSAGE: usize = 1000;

/// Takes the notices of a server about one request, and gives them to the reader of the run.
///
/// The value for the reader is JSON with the fields of the protocol: `progress`, and `total` and `message` when the server gave them. The
/// message is a text of the server: do not trust it.
///
/// It never waits. Only the newest value is kept, so a server with many notices does not slow the call.
#[derive(Debug, Clone)]
pub struct CallProgress {
    reader: Progress,
    /// The largest number so far.
    done: Arc<Mutex<Option<f64>>>,
}

impl CallProgress {
    /// For one new request.
    #[must_use]
    pub fn new(reader: Progress) -> Self {
        Self {
            reader,
            done: Arc::default(),
        }
    }

    /// The request is over. What the server says about it now is late: the next request of the call has a listener of its own.
    pub(crate) fn end(&self) {
        // No number is larger.
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(f64::INFINITY);
    }

    /// Takes one notice. A smaller number than before is an old notice or a mistake of the server, and does not count.
    pub fn tell(&self, done: f64, total: Option<f64>, message: Option<&str>) {
        if !done.is_finite() {
            return;
        }
        let mut last = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        if last.is_some_and(|last| done < last) {
            return;
        }
        *last = Some(done);
        let mut value = JsonMap::new();
        value.insert("progress".to_owned(), done.into());
        if let Some(total) = total.filter(|total| total.is_finite()) {
            value.insert("total".to_owned(), total.into());
        }
        if let Some(message) = message {
            let message: String = message.chars().take(MAX_MESSAGE).collect();
            value.insert("message".to_owned(), message.into());
        }
        // Under the lock, so that an older value cannot come after a newer one.
        self.reader.report(Value::Object(value));
    }
}
