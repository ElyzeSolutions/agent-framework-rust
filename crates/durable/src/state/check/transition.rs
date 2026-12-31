//! What a write must not change.

use agent_framework_core::types::{JsonMap, Result};
use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::{Instant, check_state};
use crate::invalid;
use crate::state::SCHEMA;
use crate::state::proofs::{check_mark, is_forgotten};

/// Checks that a new state keeps each finished turn of the old one, byte for byte.
///
/// Only an answer whose time is over can go. A receipt can go when the state says until when it forgot them: without that the turn
/// would run again.
pub(crate) fn check_transition(old: &JsonMap, new: &JsonMap, now: DateTime<Utc>) -> Result<()> {
    check_state(old)?;
    check_state(new)?;
    if old.get("schemaVersion") != Some(&Value::from(SCHEMA)) {
        return Ok(());
    }
    if new.get("schemaVersion") != old.get("schemaVersion") {
        return Err(invalid(
            "Committed shared completion state cannot be downgraded.",
        ));
    }
    check_mark(old, new)?;
    let part = |state: &JsonMap, name: &str| -> JsonMap {
        let part = state.get("data").and_then(|data| data.get(name));
        part.and_then(Value::as_object).cloned().unwrap_or_default()
    };
    let (receipts, results) = (
        part(new, "completionReceipts"),
        part(new, "terminalResults"),
    );
    let old_results = part(old, "terminalResults");
    for (key, before) in &part(old, "completionReceipts") {
        let Some(after) = receipts.get(key) else {
            if is_forgotten(before, new, now)? {
                continue;
            }
            return Err(invalid("A committed completion receipt cannot be removed."));
        };
        let state = |receipt: &Value| receipt["resultState"] == "available";
        let expected = if state(before) && !state(after) {
            expired(before, after, now)?
        } else {
            before.clone()
        };
        if expected != *after {
            return Err(invalid(
                "Committed completion identity, outcome, timestamps and metadata are immutable.",
            ));
        }
        if state(after) && old_results.get(key) != results.get(key) {
            return Err(invalid("A committed terminal result is immutable."));
        }
    }
    Ok(())
}

/// The receipt after its answer went.
fn expired(before: &Value, after: &Value, now: DateTime<Utc>) -> Result<Value> {
    let end = before.get("resultExpiresAt").ok_or_else(|| {
        invalid("Removing a result without expiry requires an explicit supported removal policy.")
    })?;
    let gone = after.get("resultUnavailableAt").unwrap_or(&Value::Null);
    let now = Instant::of(now);
    if now < Instant::read(end, "resultExpiresAt")?
        || now < Instant::read(gone, "resultUnavailableAt")?
    {
        return Err(invalid(
            "A result cannot be removed before its actual expiry or with a future removal timestamp.",
        ));
    }
    let mut expected = before.clone();
    if let Some(receipt) = expected.as_object_mut() {
        receipt.insert("resultState".to_owned(), json!("unavailable"));
        receipt.insert("resultUnavailableAt".to_owned(), gone.clone());
    }
    Ok(expected)
}
