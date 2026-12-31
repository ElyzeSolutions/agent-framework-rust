//! Finds the smallest number of old groups that makes room.

use std::collections::HashSet;

use agent_framework_core::types::{JsonMap, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::record::{self, Cost};
use super::remove::{is_bare, remove, size};
use super::watch::{Finding, Gone, Mechanism, Watch};
use super::{Place, StateCapacityError, candidates};
use crate::invalid;
use crate::state::SessionState;

/// Removes the oldest groups when the state is above the high mark.
pub(super) fn enforce(
    state: &mut SessionState,
    budget: u64,
    (high, low): (f64, f64),
    now: DateTime<Utc>,
    watch: &mut Watch,
) -> Result<usize> {
    let now_size = size(state.json())?;
    let high = part_of(budget, high);
    let mut tell = |finding, after, gone| {
        let sizes = Some((now_size, after));
        watch.record(Mechanism::Pressure, finding, sizes, Some(budget), gone);
    };
    if now_size < high {
        tell(Finding::BelowThreshold, now_size, Gone::default());
        return Ok(0);
    }
    let groups = candidates::groups(state, now)?;
    let sizes = sizes(state, &groups, now_size, now)?;
    let floor = sizes.last().copied().unwrap_or(now_size);
    let error = |target| StateCapacityError {
        size: now_size,
        budget,
        floor,
        target,
    };
    if floor >= high {
        tell(Finding::ProtectedFloor, now_size, Gone::default());
        return Err(error(high.saturating_sub(1)).into());
    }
    let target = part_of(budget, low).max(floor);
    let found = sizes.iter().enumerate().find(|(_, size)| **size <= target);
    let Some((last, bytes)) = found.map(|(last, size)| (last, *size)) else {
        tell(Finding::UnreachableTarget, now_size, Gone::default());
        return Err(error(target).into());
    };
    let places: HashSet<Place> = groups.into_iter().take(last + 1).flatten().collect();
    let removed = places.len();
    let entries = state.history().len();
    state.change(|data| {
        let history = data
            .get_mut("conversationHistory")
            .and_then(Value::as_array_mut);
        let history = history.ok_or_else(|| invalid("conversationHistory must be an array."))?;
        remove(history, &places);
        record::write(data, removed, now)
    })?;
    let gone = Gone {
        messages: removed,
        entries: entries - state.history().len(),
    };
    tell(Finding::Staged, bytes, gone);
    // Safe in a log: `removed`, `bytes` and `budget` are numbers.
    tracing::warn!(
        removed,
        bytes,
        budget,
        "The oldest messages of a conversation were removed, because its state came near to the budget."
    );
    Ok(removed)
}

/// The size of the state after each group, with the record about it. The last one is the size of what must stay.
fn sizes(
    state: &SessionState,
    groups: &[Vec<Place>],
    size_now: u64,
    now: DateTime<Utc>,
) -> Result<Vec<u64>> {
    struct Left {
        messages: usize,
        size: u64,
        is_bare: bool,
    }
    let history = state.history();
    let mut left = Vec::with_capacity(history.len());
    for entry in history {
        left.push(Left {
            messages: messages(entry).map_or(0, <[Value]>::len),
            size: size(entry)?,
            is_bare: entry.as_object().is_some_and(is_bare),
        });
    }
    let cost = Cost::of(state.data(), now)?;
    let (mut bytes, mut entries, mut removed) = (size_now, history.len(), 0);
    let mut sizes = Vec::with_capacity(groups.len());
    for group in groups {
        for (entry, message) in group {
            let Some(own) = left.get_mut(*entry) else {
                continue;
            };
            let saved = if own.messages == 1 && own.is_bare {
                // The whole entry goes, with the comma beside it.
                let comma = u64::from(entries > 1);
                entries -= 1;
                own.size + comma
            } else {
                let message = history
                    .get(*entry)
                    .and_then(|entry| messages(entry)?.get(*message));
                let saved = message.map_or(Ok(0), size)? + u64::from(own.messages > 1);
                own.size -= saved;
                saved
            };
            own.messages -= 1;
            bytes -= saved;
            removed += 1;
        }
        sizes.push(cost.size_of(bytes, removed));
    }
    Ok(sizes)
}

fn messages(entry: &Value) -> Option<&[Value]> {
    let entry: &JsonMap = entry.as_object()?;
    entry.get("messages")?.as_array().map(Vec::as_slice)
}

fn part_of(budget: u64, part: f64) -> u64 {
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a budget of a state is far below 2^52, and the part is between 0 and 1"
    )]
    let bytes = (budget as f64 * part) as u64;
    bytes
}
