//! The times that give messages their order.

use std::ops::Range;
use std::sync::{Mutex, PoisonError};

/// Gives each save a range of nanoseconds that no other save of the same history has.
#[derive(Default)]
pub(super) struct Times(Mutex<i64>);

impl Times {
    /// So many times from now on, but after the newest message in the store. None when there is no such time.
    pub(super) fn take(&self, now: i64, newest: Option<i64>, count: usize) -> Option<Range<i64>> {
        let mut free = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let start = match newest {
            Some(newest) => newest.checked_add(1)?.max(now).max(*free),
            None => now.max(*free),
        };
        let end = start.checked_add(i64::try_from(count).ok()?)?;
        *free = end;
        Some(start..end)
    }
}
