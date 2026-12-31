//! Which groups of messages may go, the oldest one first.

use std::collections::{BTreeMap, HashSet};

use agent_framework_core::types::{ContentKind, Message, Result, Role};
use chrono::{DateTime, TimeDelta, Utc};

use super::Place;
use super::groups::{Groups, calls, side_by_side};
use crate::state::{Entry, EntryKind, SessionState, StoredMessage};
use crate::time;

/// An answer without a receipt stays for this time: a caller can still look for it.
const DELIVERY_SECONDS: i64 = 60;

/// One message of the conversation, as the search for groups sees it.
struct Slot {
    place: Place,
    message: Message,
    /// The group that compaction gave it.
    saved: Option<String>,
    /// The entry of a failed turn. It goes as a whole: a part of it would look like a good answer.
    failed: Option<usize>,
    /// The model can get it again.
    is_replayable: bool,
    is_excluded: bool,
    is_held: bool,
}

/// The groups that may go. The first one has the oldest message.
pub(super) fn groups(state: &SessionState, now: DateTime<Utc>) -> Result<Vec<Vec<Place>>> {
    let slots = slots(state, now)?;
    let mut groups = Groups::new(slots.len());
    let mut held: HashSet<usize> = places(&slots, |slot| slot.is_held);

    let all: Vec<_> = slots.iter().map(|slot| &slot.message).collect();
    groups.join_equal(side_by_side(&all).into_iter().enumerate());
    groups.join_equal(numbered(&slots, |slot| slot.saved.as_deref()));
    groups.join_equal(numbered(&slots, |slot| slot.failed));

    // A failed turn or a hidden call can have the id of a call that the model sees. So the links are looked for in the conversation
    // that the model gets, with the hidden messages and without them.
    for with_hidden in [true, false] {
        let view: Vec<(usize, Message)> = (slots.iter().enumerate())
            .filter(|(_, slot)| slot.is_replayable && (with_hidden || !slot.is_excluded))
            .map(|(number, slot)| (number, without_reasoning(&slot.message)))
            .filter(|(_, message)| !message.contents.is_empty())
            .collect();
        let messages: Vec<_> = view.iter().map(|(_, message)| message).collect();
        let number = |place: usize| view.get(place).map(|(number, _)| *number);
        let beside = side_by_side(&messages).into_iter().enumerate();
        groups.join_equal(beside.filter_map(|(place, group)| Some((number(place)?, group))));
        let calls = calls(&messages);
        for (call, result) in calls.links {
            if let (Some(call), Some(result)) = (number(call), number(result)) {
                groups.join(call, result);
            }
        }
        held.extend(calls.open.into_iter().filter_map(number));
    }

    let held: HashSet<usize> = held.into_iter().map(|number| groups.root(number)).collect();
    let mut found: BTreeMap<usize, Vec<Place>> = BTreeMap::new();
    for (number, slot) in slots.iter().enumerate() {
        let group = groups.root(number);
        if !held.contains(&group) {
            found.entry(group).or_default().push(slot.place);
        }
    }
    Ok(found.into_values().collect())
}

fn places(slots: &[Slot], is: impl Fn(&Slot) -> bool) -> HashSet<usize> {
    let found = slots.iter().enumerate().filter(|(_, slot)| is(slot));
    found.map(|(number, _)| number).collect()
}

fn numbered<'a, K>(
    slots: &'a [Slot],
    key: impl Fn(&'a Slot) -> Option<K>,
) -> impl Iterator<Item = (usize, K)> {
    (slots.iter().enumerate()).filter_map(move |(number, slot)| Some((number, key(slot)?)))
}

/// The model does not get old reasoning again.
pub(super) fn without_reasoning(message: &Message) -> Message {
    let mut message = message.clone();
    let is_reasoning = |kind: &ContentKind| matches!(kind, ContentKind::Reasoning(_));
    message
        .contents
        .retain(|content| !is_reasoning(&content.kind));
    message
}

fn slots(state: &SessionState, now: DateTime<Utc>) -> Result<Vec<Slot>> {
    let protected = protected(state, now);
    let mut slots = Vec::new();
    for (number, entry) in state.entries().enumerate() {
        let is_known = entry.kind() != EntryKind::Unknown;
        let is_failed = entry.kind() == EntryKind::Error;
        for (place, stored) in entry.stored_messages().enumerate() {
            let message = if is_known && !is_failed {
                stored.message()?
            } else if is_known {
                // Nobody reads the inside of a failed turn, so it cannot be broken here.
                Message::new(Role::USER, Vec::new())
            } else {
                Message::new(Role::SYSTEM, Vec::new())
            };
            slots.push(Slot {
                place: (number, place),
                message,
                saved: stored.group().map(str::to_owned),
                failed: is_failed.then_some(number),
                is_replayable: is_known && !is_failed,
                is_excluded: stored.is_excluded(),
                is_held: !is_known
                    || protected.contains(&number)
                    || stored.is_empty()
                    || stored.is_system(),
            });
        }
    }
    Ok(slots)
}

/// The entries of the newest turn. A summary belongs to no turn.
pub(super) fn newest_turn(state: &SessionState) -> HashSet<usize> {
    let turn = |entry: &Entry<'_>| {
        let is_turn = !matches!(entry.kind(), EntryKind::Compaction | EntryKind::Unknown);
        entry
            .correlation_id()
            .filter(|_| is_turn)
            .map(str::to_owned)
    };
    let Some(newest) = state.entries().rev().find_map(|entry| turn(&entry)) else {
        return state.message_count().checked_sub(1).into_iter().collect();
    };
    of_turns(state, |id| id == newest)
}

fn of_turns(state: &SessionState, is: impl Fn(&str) -> bool) -> HashSet<usize> {
    let entries = state.entries().enumerate();
    let own = entries.filter(|(_, entry)| entry.correlation_id().is_some_and(&is));
    own.map(|(number, _)| number).collect()
}

/// The newest turn, and each turn whose answer somebody can still look for: it is young, and no receipt says that it was kept apart.
fn protected(state: &SessionState, now: DateTime<Utc>) -> HashSet<usize> {
    let mut protected = newest_turn(state);
    let limit = now - TimeDelta::seconds(DELIVERY_SECONDS);
    let mut waiting = HashSet::new();
    for (number, entry) in state.entries().enumerate() {
        let is_answer = matches!(entry.kind(), EntryKind::Response | EntryKind::Error);
        let turn = entry.correlation_id();
        let has_receipt = turn.is_some_and(|turn| state.outcome(turn).is_some());
        // Without a time nobody knows that it is old.
        let is_young = (entry.created_at().and_then(time::read)).is_none_or(|at| at > limit);
        if is_answer && !has_receipt && is_young {
            protected.insert(number);
            waiting.extend(turn.map(str::to_owned));
        }
    }
    protected.extend(of_turns(state, |turn| waiting.contains(turn)));
    protected
}

impl StoredMessage<'_> {
    /// It says nothing, so there is nothing to win.
    fn is_empty(self) -> bool {
        self.contents().is_empty()
    }
}
