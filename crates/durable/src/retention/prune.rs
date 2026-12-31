//! Removes what compaction hid.

use std::collections::HashSet;

use agent_framework_core::types::{Message, Result};
use chrono::{DateTime, Utc};
use serde_json::Value;

use super::candidates::newest_turn;
use super::groups::{Groups, calls, side_by_side};
use super::remove::remove;
use super::watch::Gone;
use super::{Place, record};
use crate::invalid;
use crate::state::{EntryKind, SessionState};

/// Removes the groups that compaction hid as a whole. `turn` is the running turn: it stays, and so does the newest one.
///
/// Tells what went. `None`: compaction hid nothing that the model could get.
pub(super) fn prune(
    state: &mut SessionState,
    turn: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<Gone>> {
    let mut protected = newest_turn(state);
    let mut places: Vec<Place> = Vec::new();
    let mut messages: Vec<Option<Message>> = Vec::new();
    let mut saved = Vec::new();
    let mut held = HashSet::new();
    let (mut is_needed, mut has_hidden) = (false, false);
    for (number, entry) in state.entries().enumerate() {
        if turn.is_some() && entry.correlation_id() == turn {
            protected.insert(number);
        }
        let is_replayable = !matches!(entry.kind(), EntryKind::Unknown | EntryKind::Error);
        for (place, stored) in entry.stored_messages().enumerate() {
            let can_go = is_replayable
                && stored.is_excluded()
                && !stored.is_system()
                && !protected.contains(&number);
            is_needed |= can_go;
            has_hidden |= is_replayable && stored.is_excluded();
            if !can_go {
                held.insert(places.len());
            }
            if let Some(group) = stored.group() {
                saved.push((places.len(), group.to_owned()));
            }
            places.push((number, place));
            // The inside of other entries is not read: it can have a form that this program does not know.
            messages.push(is_replayable.then(|| stored.message()).transpose()?);
        }
    }
    let nothing = has_hidden.then(Gone::default);
    if !is_needed {
        return Ok(nothing);
    }
    let view: Vec<(usize, &Message)> = (messages.iter().enumerate())
        .filter_map(|(number, message)| Some((number, message.as_ref()?)))
        .collect();
    let number = |place: usize| view.get(place).map(|(number, _)| *number);
    let shown: Vec<_> = view.iter().map(|(_, message)| *message).collect();
    let mut groups = Groups::new(places.len());
    let beside = side_by_side(&shown).into_iter().enumerate();
    groups.join_equal(beside.filter_map(|(place, group)| Some((number(place)?, group))));
    groups.join_equal(saved);
    let calls = calls(&shown);
    for (call, result) in calls.links {
        if let (Some(call), Some(result)) = (number(call), number(result)) {
            groups.join(call, result);
        }
    }
    held.extend(calls.open.into_iter().filter_map(number));
    let held: HashSet<usize> = held.into_iter().map(|number| groups.root(number)).collect();
    let gone: HashSet<Place> = (places.iter().enumerate())
        .filter(|(number, _)| !held.contains(&groups.root(*number)))
        .map(|(_, place)| *place)
        .collect();
    if gone.is_empty() {
        return Ok(nothing);
    }
    let entries = state.history().len();
    state.change(|data| {
        let history = data
            .get_mut("conversationHistory")
            .and_then(Value::as_array_mut);
        let history = history.ok_or_else(|| invalid("conversationHistory must be an array."))?;
        remove(history, &gone);
        record::write(data, gone.len(), now)
    })?;
    Ok(Some(Gone {
        messages: gone.len(),
        entries: entries - state.history().len(),
    }))
}
