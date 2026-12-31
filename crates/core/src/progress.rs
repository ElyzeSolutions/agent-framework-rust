//! A tool tells how far it is.

use std::fmt;

use serde_json::Value;
use tokio::sync::watch;

/// Tells the reader of a run how far a tool is. All copies are the same teller.
///
/// It keeps only the newest value. So a tool never waits for a slow reader, and without a reader nothing happens.
#[derive(Debug, Clone, Default)]
pub struct Progress(watch::Sender<Newest>);

#[derive(Default)]
struct Newest {
    value: Option<Value>,
    /// How many values came so far.
    count: u64,
    is_closed: bool,
}

/// Without the value: it can be private, and the context of a tool can be in a log.
impl fmt::Debug for Newest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut newest = f.debug_struct("Newest");
        newest.field("count", &self.count);
        newest.field("is_closed", &self.is_closed);
        newest.finish_non_exhaustive()
    }
}

impl Progress {
    /// Tells how far the tool is. The value takes the place of one that nobody has read yet. After the end of the call nobody hears
    /// it any more.
    pub fn report(&self, value: impl Into<Value>) {
        let value = value.into();
        self.0.send_if_modified(|newest| {
            if newest.is_closed {
                return false;
            }
            newest.value = Some(value);
            newest.count += 1;
            true
        });
    }

    /// The call ended. A reader still gets the last value, and then the end. The run does it: a part of the tool that works on with a
    /// copy must not tell anything about a finished call.
    pub fn close(&self) {
        self.0.send_modify(|newest| newest.is_closed = true);
    }

    /// Reads the values that come from now on. The run does it, and gives them to its reader with the id of the call.
    #[must_use]
    pub fn reader(&self) -> ProgressReader {
        let values = self.0.subscribe();
        let read = values.borrow().count;
        ProgressReader { values, read }
    }
}

/// Reads how far a tool is.
#[derive(Debug)]
pub struct ProgressReader {
    values: watch::Receiver<Newest>,
    /// The number of the last value that was read.
    read: u64,
}

impl ProgressReader {
    /// Waits for a new value. `None`: the last value was read, and the call ended or all copies of the [`Progress`] are gone.
    ///
    /// A dropped wait loses no value.
    pub async fn next(&mut self) -> Option<Value> {
        loop {
            {
                let newest = self.values.borrow_and_update();
                if newest.count > self.read {
                    self.read = newest.count;
                    return newest.value.clone();
                }
                if newest.is_closed {
                    return None;
                }
            }
            self.values.changed().await.ok()?;
        }
    }
}
