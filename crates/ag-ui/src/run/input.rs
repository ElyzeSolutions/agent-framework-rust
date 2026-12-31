//! The messages of a request, for the agent and for the screen.

use std::collections::{BTreeSet, HashMap};

use agent_framework_core::types::{Content, JsonMap, Message, Result};
use serde_json::Value;

use super::history::Turn;
use crate::json::result_text;
use crate::messages::{
    Sourced, messages_to_snapshot, read_messages, remove_duplicates, repair_history,
};
use crate::resume::{ResumeAnswer, read_answers};

/// The messages of a request.
pub(super) struct Input {
    /// The messages for the agent.
    pub(super) messages: Vec<Message>,
    /// The same messages come from the store, or from the client.
    pub(super) from_store: Vec<bool>,
    /// Stored messages that the agent does not get.
    pub(super) hidden: Vec<Message>,
    /// What the client sent and the agent does not get in this run, see [`Checked::left_out`].
    pub(super) left_out: Vec<Message>,
    /// The conversation before this run, for the snapshot.
    pub(super) before: Vec<JsonMap>,
}

/// Reads the messages of a request. `waiting` are the calls that the server still waits for.
pub(super) fn read_turn(turn: Turn, waiting: &BTreeSet<String>, repairs: bool) -> Result<Input> {
    let mut before = turn.before;
    let mut raw: Vec<_> = before.iter().cloned().map(Sourced::stored).collect();
    let hidden = read_input(&mut raw, waiting, repairs)?.messages;
    let mut raw = turn.messages;
    let Checked { messages, left_out } = read_input(&mut raw, waiting, repairs)?;
    let shown = match turn.whole {
        Some(whole) => {
            // Only to bring changed arguments into the calls that the screen shows.
            let mut whole: Vec<_> = whole.into_iter().map(Sourced::stored).collect();
            read_messages(&mut whole)?;
            whole
        }
        None => raw,
    };
    let shown = shown.into_iter().map(|read| read.message).collect();
    before.extend(messages_to_snapshot(shown)?);
    let messages = messages.into_iter();
    let (messages, from_store) = messages.map(|read| (read.message, read.from_store)).unzip();
    Ok(Input {
        messages,
        from_store,
        hidden: hidden.into_iter().map(|read| read.message).collect(),
        left_out,
        before,
    })
}

/// The messages for the agent. Decisions about approvals are never taken from them.
fn read_input(
    raw: &mut [Sourced<JsonMap>],
    waiting: &BTreeSet<String>,
    repairs: bool,
) -> Result<Checked> {
    let mut checked = without_decisions(read_messages(raw)?, waiting);
    if repairs {
        checked.messages = repair_history(checked.messages, waiting);
    }
    checked.messages = remove_duplicates(checked.messages);
    Ok(checked)
}

/// The messages after [`without_decisions`].
pub(crate) struct Checked {
    pub(crate) messages: Vec<Sourced<Message>>,
    /// Calls and results that the client sent and that do not count now. The snapshot has them all the same, and a later run can get
    /// them when nobody waits for the call any more.
    pub(crate) left_out: Vec<Message>,
}

/// The messages without what a client can make up about approvals:
///
/// - Decisions. The server makes its own ones from the answers that it checked.
/// - The calls of these decisions, when the server does not wait for them. Such a call was made up, or the server has forgotten it.
///   The model must not take it for a call that ran.
/// - The result of a call that still waits. Nobody has run it.
pub(crate) fn without_decisions(
    messages: Vec<Sourced<Message>>,
    waiting: &BTreeSet<String>,
) -> Checked {
    let mut history = History::default();
    for mut read in messages {
        let mut decided = Vec::new();
        let count = read.message.contents.len();
        read.message.contents.retain(|content| {
            let Some(decision) = content.as_approval_response() else {
                return true;
            };
            let call = decision.function_call.as_deref();
            decided.extend(call.and_then(|call| Some(call.as_function_call()?.call_id.clone())));
            false
        });
        history.is_changed |= read.message.contents.len() != count;
        for call_id in decided.iter().filter(|id| !waiting.contains(*id)) {
            history.remove_call(call_id);
        }
        history.add(read);
    }
    history.remove_results(waiting);
    if history.is_changed {
        tracing::warn!(
            "decisions or results in the messages of a client that the server does not know were left out"
        );
        history
            .messages
            .retain(|read| !read.message.contents.is_empty());
    }
    Checked {
        messages: history.messages,
        left_out: history.left_out,
    }
}

#[derive(Default)]
struct History {
    messages: Vec<Sourced<Message>>,
    /// The place of the last call with an id, and of its result.
    calls: HashMap<String, (usize, Option<usize>)>,
    left_out: Vec<Message>,
    is_changed: bool,
}

impl History {
    fn add(&mut self, read: Sourced<Message>) {
        let place = self.messages.len();
        for content in &read.message.contents {
            if let Some(call) = content.as_function_call() {
                self.calls.insert(call.call_id.clone(), (place, None));
            } else if let Some(result) = content.as_function_result()
                && let Some((_, answer)) = self.calls.get_mut(&result.call_id)
            {
                *answer = Some(place);
            }
        }
        self.messages.push(read);
    }

    /// Removes the last call with this id, when it has no result.
    fn remove_call(&mut self, call_id: &str) {
        if let Some((place, None)) = self.calls.get(call_id).copied() {
            self.leave_out(place, |content| {
                let call = content.as_function_call();
                call.is_some_and(|call| call.call_id == call_id)
            });
        }
    }

    /// Removes the results of the last calls with these ids. An earlier call can have the same id, and its result stays.
    fn remove_results(&mut self, waiting: &BTreeSet<String>) {
        for call_id in waiting {
            if let Some((_, Some(place))) = self.calls.get(call_id).copied() {
                self.leave_out(place, |content| {
                    let result = content.as_function_result();
                    result.is_some_and(|result| result.call_id == *call_id)
                });
                self.is_changed = true;
            }
        }
    }

    fn leave_out(&mut self, place: usize, is_out: impl Fn(&Content) -> bool) {
        let Some(read) = self.messages.get_mut(place) else {
            return;
        };
        let contents = std::mem::take(&mut read.message.contents);
        let (out, rest): (Vec<_>, Vec<_>) = contents.into_iter().partition(is_out);
        read.message.contents = rest;
        if !read.from_store && !out.is_empty() {
            let message = Message::new(read.message.role.clone(), out);
            self.left_out.push(message);
        }
    }
}

/// Answers to questions that are no approvals, as messages of the tool that asked.
pub(super) fn other_answers(answers: Option<&Value>, handled: &BTreeSet<String>) -> Vec<JsonMap> {
    let is_other = |answer: &ResumeAnswer| {
        let is_open = answer
            .status
            .as_deref()
            .is_none_or(|status| status == "resolved");
        is_open && !handled.contains(&answer.id)
    };
    let answers = answers.map(read_answers).into_iter().flatten();
    answers
        .filter(is_other)
        .map(|answer| {
            JsonMap::from_iter([
                ("role".to_owned(), "tool".into()),
                ("toolCallId".to_owned(), answer.id.into()),
                ("content".to_owned(), result_text(&answer.value).into()),
            ])
        })
        .collect()
}
