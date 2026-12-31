//! The start of a run: what failed runs left comes back, and an input that is there already does not come a second time.

use std::collections::HashSet;
use std::sync::Arc;

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{Content, ContentKind, Message, Result};
use agent_framework_core::{Session, keys};

use super::digest::{RequestKeys, key_of, keys_of};
use super::open_batch;
use super::settlement::{self, Settlement};

/// The input of a run, after the framework looked at what failed runs left in the session.
///
/// The model gets the history, then [`left`](Self::left), then [`new`](Self::new). An agent does this before each run:
///
/// 1. [`RunInput::read`] with the messages of the caller.
/// 2. The context providers get `new`. They can change it.
/// 3. The history is loaded. The agent removes from the start of `left` what the end of the history has already.
/// 4. [`RunInput::entries_left`] makes the entries for the loop, and [`LoopRequest::request_keys`](crate::LoopRequest::request_keys)
///    gets [`keys`](Self::keys).
/// 5. A history that saves this run saves `left` too, as a part of the input. After a good run, [`run_saved`] forgets the record.
#[derive(Debug, Clone, Default)]
pub struct RunInput {
    /// The messages of failed runs that a history perhaps does not have: inputs, calls and results, in the order of the
    /// conversation.
    pub left: Vec<Message>,
    /// The messages of the caller, without the parts that the record has.
    pub new: Vec<Message>,
    /// The marks of all messages of the caller.
    pub keys: RequestKeys,
}

impl RunInput {
    /// Reads what failed runs left in the session, and filters the input of the caller with it.
    ///
    /// A caller can send the same request again after an error. Then no tool runs again, and the model sees each message once:
    ///
    /// - a result, a call or a decision goes away when the record has the result of its call;
    /// - a text or a file goes away when the request that failed last had it. Each one serves one time, so a text that the person says
    ///   again on purpose stays.
    ///
    /// # Errors
    ///
    /// The record in the session is damaged. The run must not start: its tools could run a second time.
    pub fn read(session: &Session, messages: Vec<Message>) -> Result<Self> {
        open_batch::close(session)?;
        let request_keys = RequestKeys::of(&messages);
        let read = settlement::look(session, |record| {
            record.map(|record| (record.restore(), without_known(&messages, record)))
        })?;
        let Some((left, new)) = read else {
            return Ok(Self {
                left: Vec::new(),
                new: messages,
                keys: request_keys,
            });
        };
        settlement::start_run(session, keys_of(&messages))?;
        Ok(Self {
            left,
            new,
            keys: request_keys,
        })
    }

    /// The messages in [`left`](Self::left) as entries for the loop. They can never answer a request or start a tool.
    pub fn entries_left(&self) -> impl Iterator<Item = Entry> {
        let origin: Arc<str> = keys::SETTLEMENT.into();
        let messages = self.left.iter().cloned();
        messages.map(move |message| Entry::new(message, Origin::History(Arc::clone(&origin))))
    }
}

/// The parts of the input that the record does not have.
fn without_known(messages: &[Message], record: &Settlement) -> Vec<Message> {
    let results = || record.results().filter_map(Content::as_function_result);
    let ids: HashSet<&str> = results().filter_map(|one| one.id.as_deref()).collect();
    let call_ids: HashSet<&str> = results().map(|one| one.call_id.as_str()).collect();
    let mut request = record.last_request();
    let mut new = Vec::with_capacity(messages.len());
    let mut is_changed = false;
    for message in messages {
        let is_new = |content: &&Content| {
            let is_answered = answered_call(content).is_some_and(|(id, call_id)| {
                id.is_some_and(|id| ids.contains(id)) || call_ids.contains(call_id)
            });
            !is_answered && !key_of(message, content).is_some_and(|key| request.take(&key))
        };
        let contents: Vec<Content> = message.contents.iter().filter(is_new).cloned().collect();
        is_changed |= contents.len() < message.contents.len();
        if !contents.is_empty() {
            new.push(Message {
                contents,
                ..message.clone()
            });
        }
    }
    if is_changed {
        tracing::info!(
            "Ignored replayed input already held by the session's pending function-settlement record."
        );
    }
    new
}

/// The ids of the call that a part is about.
fn answered_call(content: &Content) -> Option<(Option<&str>, &str)> {
    match &content.kind {
        ContentKind::FunctionResult(result) => Some((result.id.as_deref(), &result.call_id)),
        ContentKind::FunctionCall(call) => Some((call.id.as_deref(), &call.call_id)),
        ContentKind::ApprovalResponse(response) => {
            let call = response.function_call.as_ref()?.as_function_call()?;
            Some((call.id.as_deref(), &call.call_id))
        }
        _ => None,
    }
}

/// After a good run, and after each history saved it. `messages` are all messages of the run: what the providers added, the input with
/// [`RunInput::left`], and the answer.
///
/// The record of the session goes away when these messages have all its results. Do not call it after a run that failed.
///
/// # Errors
///
/// The record in the session is damaged.
pub fn run_saved<'a>(
    session: &Session,
    messages: impl IntoIterator<Item = &'a Message>,
) -> Result<()> {
    settlement::forget(session, messages)?;
    settlement::drop_empty(session)
}
