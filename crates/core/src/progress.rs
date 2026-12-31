//! A tool tells how far it is.

use serde_json::Value;
use tokio::sync::watch;

/// Tells the reader of a run how far a tool is. All copies are the same teller.
///
/// It keeps only the newest value. So a tool never waits for a slow reader, and without a reader nothing happens.
#[derive(Debug, Clone, Default)]
pub struct Progress(watch::Sender<Option<Value>>);

impl Progress {
    /// Tells how far the tool is. The value takes the place of one that nobody has read yet.
    pub fn report(&self, value: impl Into<Value>) {
        self.0.send_replace(Some(value.into()));
    }

    /// Reads the values that come from now on. The run does it, and gives them to its reader with the id of the call.
    #[must_use]
    pub fn reader(&self) -> ProgressReader {
        ProgressReader(self.0.subscribe())
    }
}

/// Reads how far a tool is.
#[derive(Debug)]
pub struct ProgressReader(watch::Receiver<Option<Value>>);

impl ProgressReader {
    /// Waits for a new value. `None`: the last value was read, and all copies of the [`Progress`] are gone.
    ///
    /// A dropped wait loses no value.
    pub async fn next(&mut self) -> Option<Value> {
        self.0.changed().await.ok()?;
        self.0.borrow_and_update().clone()
    }
}
