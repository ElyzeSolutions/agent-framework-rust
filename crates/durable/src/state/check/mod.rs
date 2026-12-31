//! Checks the saved state of a session. A check only reads: it fills nothing in, and an unknown field stays an unknown field.
//!
//! The rules are the ones of the JSON schema that all languages share. Leap seconds are not supported.

mod content;
mod mailbox;
mod scalar;
mod time;
mod transition;

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use super::json::{array, object, one_of, optional_object, required, texts};
use super::{CONTRACT, SCHEMA};
use crate::invalid;

pub(crate) use content::{check_response, check_usage};
pub(crate) use scalar::{check_counter, check_identifier, is_control};
pub(crate) use time::Instant;
pub(crate) use transition::check_transition;

/// The versions that this program can read.
pub(crate) const VERSIONS: [&str; 4] = ["1.0.0", "1.1.0", "1.2.0", SCHEMA];

const ENTRIES: [&str; 4] = ["request", "response", "errorResponse", "compaction"];

/// Checks the whole state of a session in one of the [`VERSIONS`].
pub(crate) fn check_state(state: &JsonMap) -> Result<()> {
    let version = one_of(state.get("schemaVersion"), &VERSIONS, "schemaVersion")?;
    let data = required(state, "data", "state")?;
    check_contract(state)?;
    optional_object(state, "extensionData", "state")?;
    check_data(object(data, "state.data")?, version == SCHEMA)
}

/// Checks the mark that a program writes to say which rules it followed.
pub(crate) fn check_contract(state: &JsonMap) -> Result<()> {
    let Some(mark) = state.get("dafxSchema") else {
        return Ok(());
    };
    let version = state.get("schemaVersion").unwrap_or(&Value::Null);
    if *mark == json!({"contract": CONTRACT, "version": version}) {
        return Ok(());
    }
    Err(invalid(
        "Malformed or incompatible DAFX entity schema metadata.",
    ))
}

fn check_data(data: &JsonMap, is_current: bool) -> Result<()> {
    if is_current {
        required(data, "conversationHistory", "data")?;
    } else if ["terminalResults", "completionReceipts", "historyBinding"]
        .iter()
        .any(|field| data.contains_key(*field))
    {
        return Err(invalid(
            "Legacy state must not contain terminalResults, completionReceipts, or historyBinding.",
        ));
    }
    if let Some(history) = data.get("conversationHistory") {
        for entry in array(history, "conversationHistory")? {
            check_entry(object(entry, "conversation entry")?, is_current)?;
        }
    }
    optional_object(data, "session", "data")?;
    optional_object(data, "extensionData", "data")?;
    if let Some(end) = data.get("expirationTimeUtc").filter(|end| !end.is_null()) {
        Instant::read(end, "data.expirationTimeUtc")?;
    }
    if let Some(positions) = data.get("ingestedPositions") {
        for position in object(positions, "data.ingestedPositions")?.values() {
            check_counter(position, "ingested position", 0)?;
        }
    }
    if let Some(truncation) = data.get("truncation") {
        check_truncation(object(truncation, "data.truncation")?)?;
    }
    if is_current {
        mailbox::check(data)?;
    }
    Ok(())
}

fn check_truncation(truncation: &JsonMap) -> Result<()> {
    let count = required(truncation, "evictedMessageCount", "truncation")?;
    let first = required(truncation, "firstEvictedAt", "truncation")?;
    let last = required(truncation, "lastEvictedAt", "truncation")?;
    check_counter(count, "truncation.evictedMessageCount", 1)?;
    if Instant::read(last, "truncation.lastEvictedAt")?
        < Instant::read(first, "truncation.firstEvictedAt")?
    {
        return Err(invalid(
            "truncation.lastEvictedAt must not precede firstEvictedAt.",
        ));
    }
    Ok(())
}

fn check_entry(entry: &JsonMap, is_current: bool) -> Result<()> {
    let kind = if is_current {
        Some(one_of(entry.get("$type"), &ENTRIES, "entry.$type")?)
    } else {
        entry.get("$type").and_then(Value::as_str)
    };
    if !is_current && !kind.is_some_and(|kind| ENTRIES.contains(&kind)) {
        // Nobody knows what is in it.
        return Ok(());
    }
    if let Some(id) = entry.get("correlationId") {
        if !is_current {
            texts(entry, &["correlationId"], "entry")?;
        } else if kind == Some("compaction") {
            return Err(invalid(
                "Compaction must not contain correlationId, including null.",
            ));
        } else {
            check_identifier(id, "entry.correlationId")?;
        }
    }
    // Old programs wrote times in several forms. One that this program cannot read counts as no time.
    if let Some(at) = entry.get("createdAt").filter(|_| is_current) {
        Instant::read(at, "entry.createdAt")?;
    }
    if let Some(messages) = entry.get("messages") {
        content::check_messages(messages, is_current)?;
    }
    optional_object(entry, "extensionData", "entry")?;
    match kind {
        Some("request") if is_current => {
            texts(entry, &["orchestrationId", "responseType"], "entry")?;
            optional_object(entry, "responseSchema", "entry")
        }
        Some("response" | "errorResponse") => entry.get("usage").map_or(Ok(()), check_usage),
        _ => Ok(()),
    }
}
