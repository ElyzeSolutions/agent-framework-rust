//! A conversation without a session. The loop runs nothing from it, but a batch for a person and for the host must be complete.

use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{Content, Error, ErrorKind, Result};

use super::correlate::{Correlation, Kind, Occurrence, Place};
use super::mixed::{conflict, is_same};

/// Looks at each batch that waited for a person and for the host.
///
/// # Errors
///
/// A call of such a batch has no answer, or the host gave two different results for one call.
pub(crate) fn check_batches(entries: &[Entry], found: &Correlation<'_>) -> Result<()> {
    let mut batches: std::collections::BTreeMap<usize, Vec<&Occurrence<'_>>> =
        std::collections::BTreeMap::new();
    for call in &found.occurrences {
        if let Some(batch) = call.batch {
            batches.entry(batch).or_default().push(call);
        }
    }
    let is_mixed = |calls: &&Vec<&Occurrence<'_>>| {
        let is_host = |call: &&Occurrence<'_>| call.kind == Kind::Host;
        calls.iter().any(is_host) && !calls.iter().all(is_host)
    };
    for calls in batches.values().filter(is_mixed) {
        for call in calls.iter().filter(|call| call.kind == Kind::Host) {
            check_same(call, entries)?;
        }
        let is_answered = |call: &&Occurrence<'_>| {
            call.is_closed || (call.kind == Kind::Hosted && !call.responses.is_empty())
        };
        if !calls.iter().all(is_answered) {
            let text = "A mixed function-call batch requires responses for every approval and Host-owned request.";
            return Err(Error::new(ErrorKind::AgentInvalidRequest, text));
        }
    }
    Ok(())
}

/// Two results with the id of one call must say the same.
fn check_same(call: &Occurrence<'_>, entries: &[Entry]) -> Result<()> {
    let at =
        |place: &Place| -> Option<&Content> { entries.get(place.0)?.message.contents.get(place.1) };
    let mut named = call.results.iter().filter_map(at).filter(|result| {
        let result = result.as_function_result();
        result.is_some_and(|result| result.id.is_some())
    });
    let Some(first) = named.next() else {
        return Ok(());
    };
    if named.all(|result| is_same(first, result)) {
        return Ok(());
    }
    Err(conflict(call.id.unwrap_or_default()))
}
