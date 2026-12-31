//! The calls that run now. A program that crashes, or a reader that drops the stream, leaves this entry in the session. The next run
//! makes a record of it, so each call has a result, and no tool runs a second time.
//!
//! The Python version does not know the entry. So it exists only while its results are nowhere else.

use agent_framework_core::types::{Content, ContentKind, Message, Result};
use agent_framework_core::{Session, keys};
use serde::{Deserialize, Serialize};

use super::settlement::{self, Input};
use crate::batch::result::{self, NoResult};

/// The calls of one batch.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(super) struct OpenBatch {
    /// The input of the run, when the record does not have it yet.
    #[serde(default)]
    pub(super) input_messages: Vec<Message>,
    /// The marks of the request of the caller.
    #[serde(default)]
    pub(super) request_keys: Option<Vec<String>>,
    /// The answer with the calls. It is empty when a history or the service has the calls.
    #[serde(default)]
    pub(super) messages: Vec<Message>,
    pub(super) calls: Vec<OpenCall>,
    /// Messages that came after the results, and that the service has not accepted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) later: Vec<Message>,
}

/// One call of the batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct OpenCall {
    /// The call, without its arguments.
    call: Content,
    /// The tool started, so it can have an effect.
    #[serde(default)]
    is_started: bool,
    #[serde(default)]
    results: Vec<Content>,
}

impl OpenCall {
    /// A call, with the results that it has already.
    pub(super) fn new(call: &Content, results: impl IntoIterator<Item = Content>) -> Self {
        let mut call = call.clone();
        if let Some(body) = call.as_function_call_mut() {
            body.arguments = None;
        }
        Self {
            call,
            is_started: false,
            results: only_results(results),
        }
    }

    /// The results, or one result that says what is known about the call.
    fn into_results(self) -> Vec<Content> {
        if !self.results.is_empty() {
            return self.results;
        }
        let reason = if self.is_started {
            NoResult::Uncertain
        } else {
            NoResult::NotStarted
        };
        vec![result::none(&self.call, reason)]
    }
}

fn only_results(contents: impl IntoIterator<Item = Content>) -> Vec<Content> {
    let is_result = |content: &Content| content.as_function_result().is_some();
    contents.into_iter().filter(is_result).collect()
}

/// Writes the calls before the first one starts.
pub(super) fn open(session: &Session, batch: OpenBatch) {
    session.set(keys::OPEN_BATCH, batch);
}

/// Changes the entry of a call that has no result yet. A call without an open batch changes nothing.
fn change(session: &Session, call: &Content, change: impl FnOnce(&mut OpenCall)) -> Result<()> {
    if !session.contains(keys::OPEN_BATCH) {
        return Ok(());
    }
    session.update(keys::OPEN_BATCH, |batch: &mut OpenBatch| {
        let open = batch.calls.iter_mut().filter(|one| one.results.is_empty());
        let mut open = open.filter(|one| is_same(&one.call, call));
        if let Some(open) = open.next() {
            change(open);
        }
    })
}

/// Directly before a tool starts.
pub(super) fn start(session: &Session, call: &Content) -> Result<()> {
    change(session, call, |open| open.is_started = true)
}

/// Directly after a tool ended.
pub(super) fn end(session: &Session, call: &Content, contents: &[Content]) -> Result<()> {
    let results = only_results(contents.iter().cloned());
    change(session, call, |open| open.results = results)
}

/// A message came after the calls. Without an open batch there is nothing to keep it with.
pub(super) fn add_later(session: &Session, message: &Message) -> Result<()> {
    if !session.contains(keys::OPEN_BATCH) {
        return Ok(());
    }
    session.update(keys::OPEN_BATCH, |batch: &mut OpenBatch| {
        batch.later.push(message.clone());
    })
}

fn is_same(one: &Content, other: &Content) -> bool {
    let (ContentKind::FunctionCall(one), ContentKind::FunctionCall(other)) =
        (&one.kind, &other.kind)
    else {
        return false;
    };
    match (&one.id, &other.id) {
        (Some(one), Some(other)) => one == other,
        _ => one.call_id == other.call_id,
    }
}

/// The results are in the record, in the answer or at the service.
pub(super) fn remove(session: &Session) {
    session.remove(keys::OPEN_BATCH);
}

/// Moves the results of a batch that nobody finished into the record.
pub(super) fn close(session: &Session) -> Result<()> {
    let Some(batch) = session.get::<OpenBatch>(keys::OPEN_BATCH)? else {
        return Ok(());
    };
    // A program can save the session between two changes. Then the record has the results already.
    let is_recorded = settlement::has_result_of(session, |id| {
        let mut ids = batch
            .calls
            .iter()
            .filter_map(|one| crate::contents::id_of(&one.call));
        ids.any(|own| own == id)
    })?;
    if !is_recorded {
        let results = batch.calls.into_iter().flat_map(OpenCall::into_results);
        let mut made = batch.messages;
        made.push(Message::tool(results.collect()));
        made.extend(batch.later);
        let input = Input {
            messages: batch.input_messages,
            keys: batch.request_keys,
        };
        settlement::add(session, input, made)?;
    }
    remove(session);
    Ok(())
}
