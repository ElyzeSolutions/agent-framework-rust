//! Repair of a conversation with tool calls.
//!
//! A provider refuses a conversation in which a call has no result, or a result stands in the wrong place. A client can
//! send both: the person wrote before the tool was ready, or the connection broke.

use std::collections::{BTreeSet, HashMap};

use agent_framework_core::types::{Content, Message};

use super::Sourced;
use super::approval_payload::CONFIRM;

const ASSISTANT_CONTINUED: &str =
    "Tool execution skipped - assistant continued before the tool result was available.";
const USER_CONTINUED: &str = "Tool execution skipped - user provided follow-up message";
const OTHER_CONTINUED: &str =
    "Tool execution skipped - conversation continued before the tool result was available.";
const ENDED: &str =
    "Tool execution skipped - conversation ended before the tool result was available.";

/// Gives each call exactly one result, directly after the call.
///
/// - A call without a result gets a text that says "skipped", except when its id is in `protected`: then the server still
///   waits for it.
/// - A result without an open call is removed.
/// - Calls of `confirm_changes` are removed. They are a question for the screen, and the model would be confused by them.
#[must_use]
pub fn repair_history(
    messages: Vec<Sourced<Message>>,
    protected: &BTreeSet<String>,
) -> Vec<Sourced<Message>> {
    let answers = Answers::of(&messages);
    let mut repaired = Vec::with_capacity(messages.len());
    let mut open = OpenCalls::default();
    let end = messages.len();
    for (index, mut read) in messages.into_iter().enumerate() {
        let message = &mut read.message;
        match message.role.as_str() {
            "assistant" => {
                open.skip(&mut repaired, ASSISTANT_CONTINUED, protected, |id| {
                    answers.comes_after(id, index)
                });
                let before = message.contents.len();
                message.contents.retain(|content| {
                    content
                        .as_function_call()
                        .is_none_or(|call| call.name != CONFIRM)
                });
                open = OpenCalls::of(message, read.from_store);
                if before == message.contents.len() || !message.contents.is_empty() {
                    repaired.push(read);
                }
            }
            "tool" => {
                let mut answered = false;
                for result in message
                    .contents
                    .iter()
                    .filter_map(Content::as_function_result)
                {
                    answered |= open.close(&result.call_id);
                }
                if answered {
                    repaired.push(read);
                }
            }
            "user" => {
                // The framework runs these calls now.
                for response in message
                    .contents
                    .iter()
                    .filter_map(Content::as_approval_response)
                {
                    let call = response.function_call.as_deref();
                    if let Some(call) = call.and_then(Content::as_function_call) {
                        open.forget(&call.call_id);
                    }
                }
                open.skip(&mut repaired, USER_CONTINUED, protected, |id| {
                    answers.comes_after(id, index + 1)
                });
                repaired.push(read);
            }
            _ => {
                open.skip(&mut repaired, OTHER_CONTINUED, protected, |id| {
                    answers.comes_after(id, index)
                });
                repaired.push(read);
            }
        }
    }
    open.skip(&mut repaired, ENDED, protected, |id| {
        answers.comes_after(id, end)
    });
    repaired
}

/// The calls that wait for a result. One id can wait for several.
#[derive(Default)]
struct OpenCalls {
    order: Vec<String>,
    waiting: HashMap<String, usize>,
    from_store: bool,
}

impl OpenCalls {
    fn of(message: &Message, from_store: bool) -> Self {
        let mut calls = Self {
            from_store,
            ..Self::default()
        };
        for call in message
            .contents
            .iter()
            .filter_map(Content::as_function_call)
        {
            if call.call_id.is_empty() {
                continue;
            }
            let count = calls.waiting.entry(call.call_id.clone()).or_default();
            if *count == 0 {
                calls.order.push(call.call_id.clone());
            }
            *count += 1;
        }
        calls
    }

    /// Takes one call as answered. False when no call with this id waits.
    fn close(&mut self, call_id: &str) -> bool {
        match self.waiting.get_mut(call_id) {
            Some(count) if *count > 0 => {
                *count -= 1;
                true
            }
            _ => false,
        }
    }

    fn forget(&mut self, call_id: &str) {
        self.waiting.remove(call_id);
    }

    /// Adds one result for each id that still waits, and that nobody else answers.
    fn skip(
        &mut self,
        repaired: &mut Vec<Sourced<Message>>,
        text: &str,
        protected: &BTreeSet<String>,
        is_answered: impl Fn(&str) -> bool,
    ) {
        let calls = std::mem::take(self);
        for id in calls.order {
            let waits = calls.waiting.get(&id).is_some_and(|count| *count > 0);
            if !waits || protected.contains(&id) || is_answered(&id) {
                continue;
            }
            repaired.push(Sourced {
                message: Message::tool(vec![Content::function_result(id, text)]),
                from_store: calls.from_store,
            });
        }
    }
}

/// Where each call id stands, to see if a result comes later.
struct Answers(HashMap<String, Vec<(usize, bool)>>);

impl Answers {
    fn of(messages: &[Sourced<Message>]) -> Self {
        let mut places: HashMap<String, Vec<(usize, bool)>> = HashMap::new();
        for (index, read) in messages.iter().enumerate() {
            let is_assistant = read.message.role == "assistant";
            for content in &read.message.contents {
                let place = if let Some(result) = content.as_function_result() {
                    Some((&result.call_id, true))
                } else {
                    content
                        .as_function_call()
                        .filter(|_| is_assistant)
                        .map(|call| (&call.call_id, false))
                };
                if let Some((id, is_result)) = place {
                    places
                        .entry(id.clone())
                        .or_default()
                        .push((index, is_result));
                }
            }
        }
        Self(places)
    }

    /// Does a result for this id come from `start` on, before the id is used for a new call?
    ///
    /// A result of an earlier turn belongs to the call of that turn, and a result after a new call belongs to the new call.
    fn comes_after(&self, id: &str, start: usize) -> bool {
        let Some(places) = self.0.get(id) else {
            return false;
        };
        let next = places.partition_point(|(index, _)| *index < start);
        places.get(next).is_some_and(|(_, is_result)| *is_result)
    }
}
