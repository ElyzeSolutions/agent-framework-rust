//! The record that a conversation is not whole any more.

use agent_framework_core::types::{JsonMap, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::state::{Instant, check_counter};
use crate::{invalid, time};

const NAME: &str = "truncation";
const COUNT: &str = "evictedMessageCount";
const FIRST: &str = "firstEvictedAt";
const LAST: &str = "lastEvictedAt";

/// The record after `removed` more messages went. Fields that this program does not know stay.
///
/// The clock of this worker can be behind the one of the last worker. A last time before the first one would make the state invalid, so
/// the time never goes back.
///
/// # Errors
///
/// The count is above the largest number that .NET can read, or the record is not valid.
pub(crate) fn next(data: &JsonMap, removed: usize, now: DateTime<Utc>) -> Result<JsonMap> {
    let mut record = data
        .get(NAME)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let before = match record.get(COUNT) {
        Some(count) => check_counter(count, "truncation.evictedMessageCount", 1)?,
        None => 0,
    };
    let count = i64::try_from(removed)
        .ok()
        .and_then(|removed| before.checked_add(removed));
    let count = count
        .ok_or_else(|| invalid("truncation.evictedMessageCount exceeds the Int64 maximum."))?;
    let last = record
        .get(LAST)
        .map(|last| Instant::read(last, "truncation.lastEvictedAt"));
    let is_later = (last.transpose()?).is_none_or(|last| last < Instant::of(now));
    record.insert(COUNT.to_owned(), count.into());
    if is_later {
        let now = Value::from(time::write(now));
        record.entry(FIRST).or_insert_with(|| now.clone());
        record.insert(LAST.to_owned(), now);
    }
    Ok(record)
}

/// Notes that messages went.
pub(crate) fn write(data: &mut JsonMap, removed: usize, now: DateTime<Utc>) -> Result<()> {
    let record = next(data, removed, now)?;
    data.insert(NAME.to_owned(), record.into());
    Ok(())
}

/// How many bytes the record changes the state, for each count of removed messages.
pub(crate) struct Cost {
    /// The new record without the digits of its count.
    new: u64,
    /// The record that is in the state now.
    old: u64,
    before: i64,
}

impl Cost {
    pub(crate) fn of(data: &JsonMap, now: DateTime<Utc>) -> Result<Self> {
        let old = data.get(NAME);
        let before = old.and_then(|old| old.get(COUNT));
        let before = before.map_or(Ok(0), |count| {
            check_counter(count, "truncation.evictedMessageCount", 1)
        })?;
        // A state always has its conversation, so there is a comma before a new field.
        let name = ",\"truncation\":".len() as u64;
        let old = old.map(super::remove::size).transpose()?;
        let old = old.map_or(0, |old| name + old);
        // One digit is in this record, and `bytes` counts all digits.
        let mut empty = JsonMap::new();
        if let Some(record) = data.get(NAME) {
            empty.insert(NAME.to_owned(), record.clone());
        }
        if let Some(record) = empty.get_mut(NAME).and_then(Value::as_object_mut) {
            record.remove(COUNT);
        }
        let new = super::remove::size(&Value::from(next(&empty, 0, now)?))? - 1;
        Ok(Self {
            new: name + new,
            old,
            before,
        })
    }

    /// The size of the state with the new record. `size` is the one with the old record. The new record can be the smaller one.
    pub(crate) fn size_of(&self, size: u64, removed: usize) -> u64 {
        let removed = i64::try_from(removed).unwrap_or(i64::MAX);
        let count = self.before.saturating_add(removed);
        (size + self.new + count.to_string().len() as u64).saturating_sub(self.old)
    }
}
