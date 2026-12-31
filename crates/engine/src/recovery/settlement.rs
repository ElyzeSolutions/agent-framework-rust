//! The record of tool results that no history has yet. It is in the session, in the form of the Python version.

use std::collections::HashSet;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Message, Result, Role};
use agent_framework_core::{Session, keys};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::answer::is_same;
use super::digest::{Counted, keys_of, results_for, results_of};
use super::held_turn::HeldTurn;

const DAMAGED: &str = "The session contains an invalid pending function-settlement record.";
const DAMAGED_MESSAGE: &str =
    "The session contains an invalid message in its pending function-settlement record.";

/// What failed runs left. Each one has its own segment, so the conversation stays in its order.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(try_from = "SavedSettlement")]
pub(super) struct Settlement {
    runs: Vec<Segment>,
    /// The run that works now has its segment already.
    run_inputs_added: bool,
    /// The marks of the whole input of the run that works now, until it has a segment.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_request_keys: Option<Vec<String>>,
    /// Fields that this version does not know.
    #[serde(flatten)]
    other: JsonMap,
}

/// What one failed run left.
#[derive(Debug, Clone, Serialize)]
struct Segment {
    /// The input that the model got.
    input_messages: Vec<Message>,
    /// The marks of the input that the caller sent.
    request_keys: Vec<String>,
    /// The calls and the results.
    messages: Vec<Message>,
    /// Somebody stopped the run, and the program keeps such runs. The Python version does not know the field.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    is_stopped: bool,
    #[serde(flatten)]
    other: JsonMap,
}

#[derive(Deserialize)]
struct SavedSettlement {
    runs: Vec<SavedSegment>,
    #[serde(default)]
    run_inputs_added: bool,
    #[serde(default)]
    next_request_keys: Option<Vec<String>>,
    #[serde(flatten)]
    other: JsonMap,
}

#[derive(Deserialize)]
struct SavedSegment {
    input_messages: Vec<Value>,
    request_keys: Vec<String>,
    messages: Vec<Value>,
    #[serde(default)]
    is_stopped: bool,
    #[serde(flatten)]
    other: JsonMap,
}

impl TryFrom<SavedSettlement> for Settlement {
    type Error = &'static str;

    fn try_from(saved: SavedSettlement) -> Result<Self, Self::Error> {
        if saved.runs.is_empty() {
            return Err(DAMAGED);
        }
        let read = |messages: Vec<Value>| -> Result<Vec<Message>, &'static str> {
            let messages = messages.into_iter().map(serde_json::from_value);
            messages.collect::<Result<_, _>>().or(Err(DAMAGED_MESSAGE))
        };
        let mut runs = Vec::with_capacity(saved.runs.len());
        for run in saved.runs {
            runs.push(Segment {
                input_messages: read(run.input_messages)?,
                request_keys: run.request_keys,
                messages: read(run.messages)?,
                is_stopped: run.is_stopped,
                other: run.other,
            });
        }
        Ok(Self {
            runs,
            run_inputs_added: saved.run_inputs_added,
            next_request_keys: saved.next_request_keys,
            other: saved.other,
        })
    }
}

/// The input of a run, as its record keeps it.
#[derive(Default)]
pub(super) struct Input {
    pub(super) messages: Vec<Message>,
    /// `None`: the marks of `messages`.
    pub(super) keys: Option<Vec<String>>,
}

impl Settlement {
    fn messages(&self) -> impl Iterator<Item = &Message> {
        let runs = self.runs.iter();
        runs.flat_map(|run| run.input_messages.iter().chain(&run.messages))
    }

    pub(super) fn results(&self) -> impl Iterator<Item = &Content> {
        let contents = self.messages().flat_map(|message| &message.contents);
        contents.filter(|content| content.as_function_result().is_some())
    }

    /// The marks of the request that failed last. An older text that the caller sends again on purpose is new.
    pub(super) fn last_request(&self) -> Counted {
        let keys = self.runs.last().map(|run| run.request_keys.clone());
        keys.unwrap_or_default().into_iter().collect()
    }

    /// All messages in the order of the conversation.
    ///
    /// A segment that starts with results answers calls that a history has. No service takes another message between a call and its
    /// result. So decisions of a person and calls go before these results, and everything else goes behind them.
    pub(super) fn restore(&self) -> Vec<Message> {
        let mut restored = Vec::new();
        for run in &self.runs {
            let is_result = |message: &&Message| message.role == Role::TOOL;
            let answered = run.messages.iter().take_while(is_result).count();
            let (answers, rest) = run
                .messages
                .split_at_checked(answered)
                .unwrap_or((&[], &run.messages));
            let is_first = |message: &Message| answers.is_empty() || goes_first(message);
            let input = || run.input_messages.iter();
            restored.extend(input().filter(|message| is_first(message)).cloned());
            restored.extend_from_slice(answers);
            restored.extend(input().filter(|message| !is_first(message)).cloned());
            restored.extend_from_slice(rest);
        }
        restored
    }

    /// Says for each run whether these turns have it. They ended well and wait for a check, so for the runs behind the same gate they did
    /// not fail.
    fn is_held(&self, waiting: &[HeldTurn]) -> Vec<bool> {
        if waiting.is_empty() {
            return vec![false; self.runs.len()];
        }
        let mut known: Counted = results_of(waiting.iter().flat_map(HeldTurn::messages)).collect();
        let runs = self.runs.iter();
        runs.map(|run| run.is_covered_by(&mut known) || run.is_text_of(waiting))
            .collect()
    }

    /// The runs that these turns do not have.
    pub(super) fn without(&self, waiting: &[HeldTurn]) -> Self {
        let runs = self.runs.iter().zip(self.is_held(waiting));
        let runs = runs.filter(|(_, is_held)| !is_held);
        Self {
            runs: runs.map(|(run, _)| run.clone()).collect(),
            ..Self::default()
        }
    }

    /// Adds what a run made. The first time, its input goes before it.
    fn add(&mut self, input: Input, made: Vec<Message>) {
        if let Some(run) = self.runs.last_mut().filter(|_| self.run_inputs_added) {
            run.messages.extend(made);
            return;
        }
        let keys = self.next_request_keys.take().or(input.keys);
        self.runs.push(Segment {
            request_keys: keys.unwrap_or_else(|| keys_of(&input.messages)),
            input_messages: input.messages,
            messages: made,
            is_stopped: false,
            other: JsonMap::new(),
        });
        self.run_inputs_added = true;
    }

    /// True when these results are all that the record has. A record without a result has nothing to compare.
    fn is_covered_by(&self, results: impl IntoIterator<Item = String>) -> bool {
        let mut own = results_of(self.messages()).peekable();
        if own.peek().is_none() {
            return false;
        }
        let mut known: Counted = results.into_iter().collect();
        own.all(|result| known.take(&result))
    }
}

impl Segment {
    fn messages(&self) -> impl Iterator<Item = &Message> {
        self.input_messages.iter().chain(&self.messages)
    }

    /// Takes the results of this run out of the known ones. `false`: it has none, or one of them is not known.
    fn is_covered_by(&self, known: &mut Counted) -> bool {
        let mut own = results_of(self.messages()).peekable();
        own.peek().is_some() && own.all(|result| known.take(&result))
    }

    /// A stopped run can have only texts. The run after it took them into its input.
    fn is_text_of(&self, waiting: &[HeldTurn]) -> bool {
        let is_there = |one: &Message| {
            let mut inputs = waiting.iter().flat_map(HeldTurn::input);
            inputs.any(|other| is_same(one, other))
        };
        results_of(self.messages()).next().is_none() && self.messages().all(is_there)
    }
}

fn goes_first(message: &Message) -> bool {
    let is_answer = |content: &Content| {
        content.as_approval_response().is_some() || content.as_function_result().is_some()
    };
    let contents = &message.contents;
    let mut calls = contents.iter().filter_map(Content::as_function_call);
    contents.iter().all(is_answer) || calls.next().is_some()
}

/// A record that cannot be read is an error. Without the error, the next run would take its results for new, or run a tool again.
fn damaged(error: Error) -> Error {
    let is_message = std::error::Error::source(&error)
        .is_some_and(|source| source.to_string().contains(DAMAGED_MESSAGE));
    let text = if is_message { DAMAGED_MESSAGE } else { DAMAGED };
    Error::new(ErrorKind::Storage, text).with_source(error)
}

/// Looks at the record of a session.
pub(super) fn look<O>(session: &Session, look: impl FnOnce(Option<&Settlement>) -> O) -> Result<O> {
    session.read(keys::SETTLEMENT, look).map_err(damaged)
}

/// Writes what a run made into the record. Without a result there is nothing to keep: the caller sends the same input again.
pub(super) fn add(session: &Session, input: Input, made: Vec<Message>) -> Result<()> {
    let mut contents = made.iter().flat_map(|message| &message.contents);
    if !contents.any(|content| content.as_function_result().is_some()) {
        return Ok(());
    }
    session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            record.add(input, made);
        })
        .map_err(damaged)
}

/// Writes what a stopped run made. A text can be all that it has. The caller does not send the same input again: a text that comes a
/// second time is a new one. `is_complete`: the messages are all that the session knows.
pub(super) fn add_stopped(
    session: &Session,
    input: Vec<Message>,
    made: Vec<Message>,
    is_complete: bool,
    mark: impl FnMut(&mut Message),
) -> Result<()> {
    if input.is_empty() && made.is_empty() && !has_input(session)? {
        return Ok(());
    }
    session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            if is_complete {
                *record = Settlement::default();
            }
            let input = Input {
                messages: input,
                keys: Some(Vec::new()),
            };
            record.add(input, made);
            if let Some(run) = record.runs.last_mut() {
                run.request_keys.clear();
                run.is_stopped = true;
                run.messages.iter_mut().for_each(mark);
            }
        })
        .map_err(damaged)
}

/// The messages of the last run, when somebody stopped it.
pub(super) fn stopped_messages(session: &Session) -> Result<Option<Vec<Message>>> {
    look(session, |record| {
        let record = record.filter(|record| record.run_inputs_added)?;
        let run = record.runs.last().filter(|run| run.is_stopped)?;
        Some(run.messages.clone())
    })
}

/// Adds messages to the segment of this run, when it has one.
pub(super) fn add_later(session: &Session, message: &Message) -> Result<bool> {
    if !has_input(session)? {
        return Ok(false);
    }
    session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            record.add(Input::default(), vec![message.clone()]);
        })
        .map_err(damaged)?;
    Ok(true)
}

/// True when the record has a segment of the run that works now.
pub(super) fn has_input(session: &Session) -> Result<bool> {
    look(session, |record| {
        record.is_some_and(|record| record.run_inputs_added)
    })
}

/// True when the record has a result of a call with such an id.
pub(super) fn has_result_of(session: &Session, is_own: impl Fn(&str) -> bool) -> Result<bool> {
    look(session, |record| {
        let mut results = record.into_iter().flat_map(Settlement::results);
        results.any(|result| crate::contents::id_of(result).is_some_and(&is_own))
    })
}

/// A new run starts. Its input goes into a segment of its own.
pub(super) fn start_run(session: &Session, request_keys: Vec<String>) -> Result<()> {
    session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            record.run_inputs_added = false;
            record.next_request_keys = Some(request_keys);
        })
        .map_err(damaged)
}

/// Removes the record when these messages have all its results.
pub(super) fn forget<'a>(
    session: &Session,
    messages: impl IntoIterator<Item = &'a Message>,
) -> Result<()> {
    let is_covered = look(session, |record| {
        record.is_some_and(|record| {
            let own = record.results().filter_map(Content::as_function_result);
            let own: HashSet<&str> = own.map(|result| result.call_id.as_str()).collect();
            record.is_covered_by(results_for(messages, |id| own.contains(id)))
        })
    })?;
    if is_covered {
        session.remove(keys::SETTLEMENT);
    }
    Ok(())
}

/// Removes the runs whose results these messages have. Other runs of the session can still wait for their save.
pub(super) fn forget_runs<'a>(
    session: &Session,
    messages: impl IntoIterator<Item = &'a Message>,
) -> Result<()> {
    if !session.contains(keys::SETTLEMENT) {
        return Ok(());
    }
    let mut known: Counted = results_of(messages).collect();
    let is_empty = session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            record.runs.retain(|run| !run.is_covered_by(&mut known));
            record.runs.is_empty()
        })
        .map_err(damaged)?;
    if is_empty {
        session.remove(keys::SETTLEMENT);
    }
    Ok(())
}

/// Removes the results that a history has, with everything before them in their run. Gives what is left. The runs of these waiting turns
/// stay in the record until their save: a check can still say no. They are not in the answer.
pub(super) fn forget_stored(
    session: &Session,
    waiting: &[HeldTurn],
    is_stored: impl Fn(&Message) -> bool,
) -> Result<Vec<Message>> {
    let (left, is_empty) = session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            let is_held = record.is_held(waiting);
            let runs = record.runs.iter_mut().zip(is_held);
            for (run, _) in runs.filter(|(_, is_held)| !is_held) {
                if let Some(last) = run.messages.iter().rposition(&is_stored) {
                    run.input_messages.clear();
                    run.messages.drain(..=last);
                }
            }
            record
                .runs
                .retain(|run| !(run.input_messages.is_empty() && run.messages.is_empty()));
            (record.without(waiting).restore(), record.runs.is_empty())
        })
        .map_err(damaged)?;
    if is_empty {
        session.remove(keys::SETTLEMENT);
    }
    Ok(left)
}

/// True when the record has only texts. They come from an earlier run that somebody stopped, or from the person in this run.
pub(super) fn has_only_texts(session: &Session) -> Result<bool> {
    look(session, |record| {
        record.is_some_and(|record| record.results().next().is_none())
    })
}

/// The results do not exist as messages any more, only as texts.
pub(super) fn is_covered<I: IntoIterator<Item = String>>(
    session: &Session,
    results: impl FnOnce() -> I,
) -> Result<bool> {
    look(session, |record| {
        record.is_some_and(|record| record.is_covered_by(results()))
    })
}

/// A history has all results so far, and the input of the run that works now. Later results of the run must not bring the input
/// back. So the record keeps one empty segment with the marks of the input.
pub(super) fn commit(session: &Session) -> Result<()> {
    session
        .update(keys::SETTLEMENT, |record: &mut Settlement| {
            let last = record.runs.pop().map(|run| run.request_keys);
            let request_keys = record.next_request_keys.take().or(last);
            record.runs = vec![Segment {
                input_messages: Vec::new(),
                request_keys: request_keys.unwrap_or_default(),
                messages: Vec::new(),
                is_stopped: false,
                other: JsonMap::new(),
            }];
            record.run_inputs_added = true;
        })
        .map_err(damaged)
}

/// Removes a record that has only the marks of an input. A text of an earlier run stays.
pub(super) fn drop_committed(session: &Session) -> Result<()> {
    let is_empty = look(session, |record| {
        record.is_some_and(|record| record.messages().next().is_none())
    })?;
    if is_empty {
        session.remove(keys::SETTLEMENT);
    }
    Ok(())
}

/// Removes a record without a result. The run ended, and a history has everything.
pub(super) fn drop_empty(session: &Session) -> Result<()> {
    if has_only_texts(session)? {
        session.remove(keys::SETTLEMENT);
    }
    Ok(())
}
