//! How much a hook can add to a run.

use std::io::{self, Write};

use agent_framework_core::types::Error;
use serde_json::Value;

use crate::wire::unusable;

/// How many bytes of JSON the changes of one event can add. A hook that rewrites a text needs little; more than this is a mistake, and
/// the next request to the model would carry it.
pub(crate) const MOST_ADDED: usize = 1024 * 1024;

/// # Errors
///
/// The new value is more than [`MOST_ADDED`] bytes longer than the old one.
pub(crate) fn check(before: &Value, after: &Value) -> Result<(), Error> {
    let most = size(before).saturating_add(MOST_ADDED);
    if size(after) <= most {
        return Ok(());
    }
    Err(unusable(format!(
        "agent-hooks transform is too large: it can add at most {MOST_ADDED} bytes."
    )))
}

/// Counts the bytes of the JSON without a copy of it.
fn size(value: &Value) -> usize {
    struct Count(usize);
    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.saturating_add(bytes.len());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // A value in memory always has a JSON form, and the counter takes each byte.
    if serde_json::to_writer(&mut count, value).is_err() {
        return usize::MAX;
    }
    count.0
}
