//! Removal of messages that a client sent twice.

use std::collections::{HashMap, HashSet, VecDeque};

use agent_framework_core::types::{Content, FunctionResult, Message};

use super::Sourced;
use crate::json::is_filled;

/// Removes messages that came before.
///
/// Two messages with the same id are the same message. Without an id, the content decides. A call id can come back in a
/// later turn, so each call keeps its own result; more results than calls are repeats. A result with a value replaces an
/// empty one.
#[must_use]
pub fn remove_duplicates(messages: Vec<Sourced<Message>>) -> Vec<Sourced<Message>> {
    let mut seen = HashSet::new();
    let mut results = Results::default();
    let mut kept: Vec<Sourced<Message>> = Vec::with_capacity(messages.len());
    for read in messages {
        let message = &read.message;
        let answer = message
            .contents
            .first()
            .and_then(Content::as_function_result)
            .filter(|_| message.role == "tool");
        if let Some(result) = answer {
            match results.place(result, kept.len()) {
                Place::New => kept.push(read),
                Place::Instead(position) => {
                    if let Some(empty) = kept.get_mut(position) {
                        *empty = read;
                    }
                }
                Place::Repeat => {}
            }
            continue;
        }
        let mut calls: Vec<&str> = message
            .contents
            .iter()
            .filter_map(Content::as_function_call)
            .map(|call| call.call_id.as_str())
            .filter(|id| !id.is_empty() && message.role == "assistant")
            .collect();
        calls.sort_unstable();
        if seen.insert(key(message, &calls)) {
            for id in calls {
                results.add_call(id);
            }
            kept.push(read);
        }
    }
    kept
}

/// What makes a message the same message.
fn key(message: &Message, calls: &[&str]) -> (&'static str, String) {
    if let Some(id) = message.message_id.as_ref().filter(|id| !id.is_empty()) {
        return ("id", id.clone());
    }
    let written = |value| serde_json::to_string(&value).unwrap_or_default();
    if calls.is_empty() {
        let contents: Vec<_> = message.contents.iter().map(Content::to_json).collect();
        let contents = serde_json::to_value(contents).unwrap_or_default();
        ("content", format!("{}{}", message.role, written(contents)))
    } else {
        ("calls", written(calls.into()))
    }
}

enum Place {
    New,
    Instead(usize),
    Repeat,
}

#[derive(Default)]
struct Results(HashMap<String, Slots>);

#[derive(Default)]
struct Slots {
    /// Calls that have no result yet.
    open: usize,
    is_known: bool,
    /// The kept results without a value.
    empty: VecDeque<usize>,
}

impl Results {
    fn add_call(&mut self, id: &str) {
        let slots = self.0.entry(id.to_owned()).or_default();
        slots.open += 1;
        slots.is_known = true;
    }

    fn place(&mut self, result: &FunctionResult, next: usize) -> Place {
        let has_value = result.result.as_ref().is_some_and(is_filled);
        let slots = self.0.entry(result.call_id.clone()).or_default();
        if slots.open == 0 && slots.is_known {
            if !has_value {
                return Place::Repeat;
            }
            return slots
                .empty
                .pop_front()
                .map_or(Place::Repeat, Place::Instead);
        }
        slots.open = slots.open.saturating_sub(1);
        slots.is_known = true;
        if !has_value {
            slots.empty.push_back(next);
        }
        Place::New
    }
}
