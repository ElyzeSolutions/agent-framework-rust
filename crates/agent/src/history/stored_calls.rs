//! Finds the messages of a run that a store has, although the run heard of an error.
//!
//! The session then keeps the calls and the results of the run, and the next run brings them again. The store has them too, with the
//! answer of the model behind them, or only a part of them. No service accepts a request with one call two times.

use std::collections::HashMap;

use agent_framework_core::transcript::Marks;
use agent_framework_core::types::{Content, Message};

use super::is_excluded;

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
    /// A store gets the messages in their order. So when it has a result, it has everything before it too. A call is a weaker proof,
    /// because a conversation can get an old call again behind a new question. There, all messages before it must be the same.
    pub(crate) fn behind<'b>(&self, incoming: &'b [Message]) -> &'b [Message] {
        let last = incoming.iter().rposition(|one| self.has_results(one));
        let rest = last.and_then(|last| incoming.get(last + 1..));
        let rest = rest.unwrap_or(incoming);
        let call = rest.iter().rposition(|one| self.has_calls(one));
        let Some((sent, behind)) = call.and_then(|call| rest.split_at_checked(call + 1)) else {
            return rest;
        };
        if self.has_run(sent) { behind } else { rest }
    }

    /// True when these messages stand in the store, up to their last call. The start can be missing: a load can have a limit. A summary
    /// that compaction put between them does not count.
    fn has_run(&self, run: &[Message]) -> bool {
        let id = run.last().and_then(|last| call_ids(last).next());
        let place = id.and_then(|id| self.calls.get(id));
        let Some(stored) = place.and_then(|place| self.messages.get(..=*place)) else {
            return false;
        };
        let stored = stored.iter().rev().filter(|message| !is_summary(message));
        let mut both = stored.zip(run.iter().rev());
        both.all(|(known, message)| is_same(known, message))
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

/// A store can give a message an id of its own, so only the role and the contents count.
fn is_same(one: &Message, other: &Message) -> bool {
    let contents = || one.contents.iter().zip(&other.contents);
    one.role == other.role
        && one.contents.len() == other.contents.len()
        && contents().all(|(one, other)| json(one) == json(other))
}

/// The JSON of a part is the same before and after a store wrote it.
fn json(content: &Content) -> Option<serde_json::Value> {
    serde_json::to_value(content).ok()
}
