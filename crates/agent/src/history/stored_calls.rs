//! Finds the messages of a run that a store has, although the run heard of an error.
//!
//! The session then keeps the calls and the results of the run, and the next run brings them again. The store has them too, with the
//! answer of the model behind them, or only a part of them. No service accepts a request with one call two times.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use agent_framework_core::transcript::Marks;
use agent_framework_core::types::{Content, Message};

use super::is_excluded;
use super::overlap::id_of;

/// The calls and results in the messages of a store. The framework gives each call an id of its own, and the result has it too.
pub(crate) struct Stored<'a> {
    messages: &'a [Message],
    calls: HashMap<&'a str, usize>,
    results: HashMap<&'a str, (usize, &'a Content)>,
}

impl<'a> Stored<'a> {
    pub(crate) fn of(messages: &'a [Message]) -> Self {
        let (mut calls, mut results) = (HashMap::new(), HashMap::new());
        for (place, message) in messages.iter().enumerate() {
            // A result cannot come behind a call that the model does not see any more.
            if !is_excluded(message) {
                calls.extend(call_ids(message).map(|id| (id, place)));
            }
            for content in &message.contents {
                results.extend(result_id(content).map(|id| (id, (place, content))));
            }
        }
        Self {
            messages,
            calls,
            results,
        }
    }

    /// True for a message with results, when the store has each of them.
    pub(crate) fn has_results(&self, message: &Message) -> bool {
        let mut others = message.contents.iter();
        let has_others = others.any(|content| content.as_function_result().is_none());
        let is_stored = |content: &Content| {
            let known = result_id(content).and_then(|id| self.results.get(id));
            known.is_some_and(|(place, known)| {
                json(known) == json(content) && (!has_others || self.is_at(*place, message))
            })
        };
        let results = message.contents.iter();
        let mut results = results
            .filter(|content| content.as_function_result().is_some())
            .peekable();
        results.peek().is_some() && results.all(is_stored)
    }

    /// True for a message with calls, when the store has each of them.
    pub(crate) fn has_calls(&self, message: &Message) -> bool {
        let mut ids = call_ids(message);
        ids.next().is_some_and(|id| self.calls.contains_key(id))
            && ids.all(|id| self.calls.contains_key(id))
    }

    /// The messages that the store does not have.
    ///
    /// A known call or result alone is no proof: a conversation can get an old one again behind a new question. So the messages before it
    /// must be the ones of the store too.
    pub(crate) fn behind<'b>(&self, incoming: &'b [Message]) -> &'b [Message] {
        let mut count = 0;
        // The place in the store of the last message that it has.
        let mut last = None;
        for (index, message) in incoming.iter().enumerate() {
            let Some(places) = self.places_of(message) else {
                continue;
            };
            let before = incoming.get(count..index).unwrap_or_default();
            if !self.has_before(before, last, *places.start()) {
                break;
            }
            count = index + 1;
            last = Some(*places.end());
        }
        incoming.get(count..).unwrap_or_default()
    }

    /// Where the store has this message with calls or results.
    fn places_of(&self, message: &Message) -> Option<RangeInclusive<usize>> {
        if self.has_results(message) {
            let places = || {
                let ids = message.contents.iter().filter_map(result_id);
                ids.filter_map(|id| Some(self.results.get(id)?.0))
            };
            return Some(places().min()?..=places().max()?);
        }
        let place = *self.calls.get(call_ids(message).next()?)?;
        self.is_at(place, message).then_some(place..=place)
    }

    /// True when these messages stand in the store directly before `place`, and behind `last`.
    ///
    /// Without `last` the start can be missing on both sides: a load can have a limit. What compaction hid or put between them does not
    /// count.
    fn has_before(&self, messages: &[Message], last: Option<usize>, place: usize) -> bool {
        let start = match last {
            None => 0,
            // One message of the store can have the results of several ones.
            Some(last) if last == place => return messages.is_empty(),
            Some(last) => last + 1,
        };
        let Some(stored) = self.messages.get(start..place) else {
            return false;
        };
        let is_between = |known: &Message| is_summary(known) || is_excluded(known);
        let mut stored = stored.iter().rev();
        for message in messages.iter().rev() {
            loop {
                let Some(known) = stored.next() else {
                    return last.is_none();
                };
                if is_same(known, message) || has_same_calls(known, message) {
                    break;
                }
                if !is_between(known) {
                    return false;
                }
            }
        }
        last.is_none() || stored.all(is_between)
    }

    fn is_at(&self, place: usize, message: &Message) -> bool {
        let known = self.messages.get(place);
        known.is_some_and(|known| is_same(known, message))
    }
}

/// The framework ids of the calls in a message.
pub(crate) fn call_ids(message: &Message) -> impl Iterator<Item = &str> {
    let calls = message
        .contents
        .iter()
        .filter_map(Content::as_function_call);
    calls.filter_map(|call| call.id.as_deref())
}

fn result_id(content: &Content) -> Option<&str> {
    content.as_function_result()?.id.as_deref()
}

fn is_summary(message: &Message) -> bool {
    let group = Marks::read(&message.additional_properties).group;
    group.is_some_and(|group| !group.summary_of_messages.is_empty())
}

/// A result proves its call, also when the text around the call is another one now.
fn has_same_calls(one: &Message, other: &Message) -> bool {
    call_ids(one).next().is_some() && call_ids(one).eq(call_ids(other))
}

/// The role and the contents count. A store can give an id to a message that had none, so ids count only when both have one.
fn is_same(one: &Message, other: &Message) -> bool {
    let contents = || one.contents.iter().zip(&other.contents);
    let ids = id_of(one).zip(id_of(other));
    ids.is_none_or(|(one, other)| one == other)
        && one.role == other.role
        && one.contents.len() == other.contents.len()
        && contents().all(|(one, other)| json(one) == json(other))
}

/// The JSON of a part is the same before and after a store wrote it.
fn json(content: &Content) -> Option<serde_json::Value> {
    serde_json::to_value(content).ok()
}
