//! How long the proofs of finished turns stay.
//!
//! Without a limit a long conversation comes to a size that no scheduler takes, and it cannot do any more turns. When a proof goes, the
//! state notes the time of its turn. So a request from before that time never runs as a new one.

use std::time::Duration;

use agent_framework_core::types::{JsonMap, Result};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::check::Instant;
use super::{EXTENSIONS, SessionState, delivery};
use crate::{invalid, time};

/// Beside the data, where each program keeps the fields that it does not know.
const KEY: &str = "agentFrameworkRust.forgottenProofs";
const VERSION: u64 = 1;
/// No proof goes before this time. A scheduler gives a request out again after seconds or minutes, and a caller sends it again soon.
const FLOOR: Duration = Duration::from_hours(1);
/// The clock of a caller can be ahead of the one of the worker. A new request is at least [`FLOOR`] younger than the last lost proof, so
/// this is safe on both sides.
const DRIFT: Duration = Duration::from_mins(30);

/// How long an agent remembers that a turn finished.
///
/// The proof is why a request that comes again does not run again. A proof goes when it is older than `age`, and the oldest ones go when
/// there are more than `count`. But each one stays for an hour at least: a scheduler gives a request out again in that time.
///
/// A request that is older than a proof that went gets a clear error, and the agent does not run. For that the caller must give
/// [`DurableRunRequest::created_at`](crate::DurableRunRequest::created_at), as the clients of all languages do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ProofLimit {
    /// The longest time. Default: 30 days.
    pub age: Duration,
    /// The largest number. Default: 1,000, which is about a third of the largest state.
    pub count: usize,
}

impl Default for ProofLimit {
    fn default() -> Self {
        Self {
            age: Duration::from_hours(24 * 30),
            count: 1_000,
        }
    }
}

impl ProofLimit {
    /// The default limit.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the longest time.
    #[must_use]
    pub fn with_age(mut self, age: Duration) -> Self {
        self.age = age;
        self
    }

    /// Sets the largest number.
    #[must_use]
    pub fn with_count(mut self, count: usize) -> Self {
        self.count = count;
        self
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.age < FLOOR || self.count == 0 {
            return Err(invalid(
                "The proof of a turn must stay for an hour at least, and one proof must have a place.",
            ));
        }
        Ok(())
    }
}

impl SessionState {
    /// Removes the proofs that are over the limit, and tells how many. A turn whose answer is still there keeps its proof.
    pub(crate) fn forget_proofs(
        &mut self,
        limit: &ProofLimit,
        now: DateTime<Utc>,
    ) -> Result<usize> {
        let receipts = self
            .data()
            .get("completionReceipts")
            .and_then(Value::as_object);
        let mut old = Vec::new();
        for (id, receipt) in receipts.into_iter().flatten() {
            let end = receipt.get("completedAt").and_then(Value::as_str);
            if receipt["resultState"] == "unavailable"
                && let Some(end) = end.and_then(time::read)
                && age(end, now) >= FLOOR
            {
                old.push((end, id.clone()));
            }
        }
        let surplus = receipts.map_or(0, JsonMap::len).saturating_sub(limit.count);
        old.sort_unstable();
        let mut number = 0;
        old.retain(|(end, _)| {
            number += 1;
            number <= surplus || age(*end, now) > limit.age
        });
        let Some((last, _)) = old.last() else {
            return Ok(0);
        };
        let last = before(&self.0)?.map_or(*last, |mark| mark.max(*last));
        let mut new = self.clone();
        new.set_extension(
            KEY,
            json!({"version": VERSION, "before": time::write(last)}),
        )?;
        delivery::remove_receipts(&mut new.0, old.iter().map(|(_, id)| id.as_str()))?;
        new.check_follows(self, now)?;
        *self = new;
        Ok(old.len())
    }

    /// The turn of a request with this time can have finished, and its proof is gone.
    pub(crate) fn is_before_proofs(&self, at: Option<DateTime<Utc>>) -> Result<bool> {
        let mark = before(&self.0)?;
        Ok(mark.zip(at).is_some_and(|(mark, at)| age(mark, at) < DRIFT))
    }
}

fn age(at: DateTime<Utc>, now: DateTime<Utc>) -> Duration {
    (now - at).to_std().unwrap_or_default()
}

/// The end of the last turn whose proof went.
fn before(state: &JsonMap) -> Result<Option<DateTime<Utc>>> {
    let Some(mark) = state.get(EXTENSIONS).and_then(|all| all.get(KEY)) else {
        return Ok(None);
    };
    let at = mark.get("before").and_then(Value::as_str);
    let at = at.filter(|_| mark["version"] == VERSION);
    at.and_then(time::read).map(Some).ok_or_else(|| {
        // Without the mark an old request could run again.
        invalid(format!(
            "The '{KEY}' metadata is malformed or unsupported. The state was not changed."
        ))
    })
}

/// Whether the new state says that the proof of this turn went, and the turn is old enough.
pub(super) fn is_forgotten(receipt: &Value, new: &JsonMap, now: DateTime<Utc>) -> Result<bool> {
    let end = receipt.get("completedAt").and_then(Value::as_str);
    let Some((end, mark)) = end.and_then(time::read).zip(before(new)?) else {
        return Ok(false);
    };
    let answer = receipt.get("resultExpiresAt");
    let answer = answer.map(|end| Instant::read(end, "resultExpiresAt"));
    let has_answer = receipt["resultState"] == "available"
        && answer.transpose()?.is_none_or(|end| end > Instant::of(now));
    Ok(!has_answer && end <= mark && age(end, now) >= FLOOR)
}

/// The mark may only move on.
pub(super) fn check_mark(old: &JsonMap, new: &JsonMap) -> Result<()> {
    if before(old)? <= before(new)? {
        return Ok(());
    }
    Err(invalid(
        "The time of the forgotten completion receipts cannot go back.",
    ))
}
