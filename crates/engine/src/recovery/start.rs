//! The start of a run: what failed runs left comes back, and an input that is there already does not come a second time.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::transcript::{Entry, Origin};
use agent_framework_core::types::{Content, ContentKind, Message, Result};
use agent_framework_core::{Session, keys};

use super::digest::{RequestKeys, key_of, keys_of};
use super::held_turn::HeldTurn;
use super::open_batch;
use super::settlement::{self, Settlement};

/// The input of a run, after the framework looked at what failed runs left in the session.
///
/// The model gets the history, then [`left`](Self::left), then [`new`](Self::new). An agent does this before each run:
///
/// 1. [`RunInput::read`] with the messages of the caller.
/// 2. The context providers get `new`. They can change it.
/// 3. The history is loaded. The agent removes from the start of `left` what the end of the history has already, see
///    [`RunInput::forget_stored`].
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
    /// The texts and files of the caller that are not in `new`, because the request that failed last had them. When the history has all
    /// of [`left`](Self::left), and nothing is new, the caller asks again: they are the input then.
    pub again: Vec<Message>,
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
        Self::read_behind(session, &[], messages)
    }

    /// The same as [`read`](Self::read), for a run behind a [`SaveGate`](crate::SaveGate) where these turns wait. They did not fail, and
    /// the run gets them as history. So nothing of them comes back here, and a text that the caller says again is new. The record keeps
    /// them, because the check can still say no.
    ///
    /// # Errors
    ///
    /// The same as for [`read`](Self::read).
    pub fn read_behind(
        session: &Session,
        waiting: &[HeldTurn],
        messages: Vec<Message>,
    ) -> Result<Self> {
        open_batch::close(session)?;
        let request_keys = RequestKeys::of(&messages);
        let read = settlement::look(session, |record| {
            let record = record?;
            let record = if waiting.is_empty() {
                Cow::Borrowed(record)
            } else {
                Cow::Owned(record.without(waiting))
            };
            Some((record.restore(), without_known(&messages, &record)))
        })?;
        let Some((left, (new, again))) = read else {
            return Ok(Self {
                new: messages,
                keys: request_keys,
                ..Self::default()
            });
        };
        settlement::start_run(session, keys_of(&messages))?;
        Ok(Self {
            left,
            new,
            again,
            keys: request_keys,
        })
    }

    /// Forgets the results that a history has, with everything before them. A save can work and still give an error, for example when
    /// the answer of a database is lost.
    ///
    /// `waiting` are the turns that [`read_behind`](Self::read_behind) got. `is_stored` says for a message with results whether the
    /// history has them. Do it before the agent looks at [`left`](Self::left).
    ///
    /// # Errors
    ///
    /// The record in the session is damaged.
    pub fn forget_stored(
        &mut self,
        session: &Session,
        waiting: &[HeldTurn],
        is_stored: impl Fn(&Message) -> bool,
    ) -> Result<()> {
        if self.left.iter().any(&is_stored) {
            self.left = settlement::forget_stored(session, waiting, is_stored)?;
        }
        Ok(())
    }

    /// The messages in [`left`](Self::left) as entries for the loop. They can never answer a request or start a tool.
    pub fn entries_left(&self) -> impl Iterator<Item = Entry> {
        let origin: Arc<str> = keys::SETTLEMENT.into();
        let messages = self.left.iter().cloned();
        messages.map(move |message| Entry::new(message, Origin::History(Arc::clone(&origin))))
    }
}

/// The parts of the input that the record does not have, and the texts and files that it has.
fn without_known(messages: &[Message], record: &Settlement) -> (Vec<Message>, Vec<Message>) {
    let mut answered = Answered::of(record.results());
    let mut request = record.last_request();
    let mut new = Vec::with_capacity(messages.len());
    let mut again = Vec::new();
    let mut is_changed = false;
    for message in messages {
        let (mut fresh, mut known) = (Vec::new(), Vec::new());
        for content in &message.contents {
            if answered.has(content) {
                continue;
            }
            let is_known = key_of(message, content).is_some_and(|key| request.take(&key));
            let part = if is_known { &mut known } else { &mut fresh };
            part.push(content.clone());
        }
        is_changed |= fresh.len() < message.contents.len();
        for (list, contents) in [(&mut new, fresh), (&mut again, known)] {
            if !contents.is_empty() {
                list.push(Message {
                    contents,
                    ..message.clone()
                });
            }
        }
    }
    if is_changed {
        tracing::info!(
            "Ignored replayed input already held by the session's pending function-settlement record."
        );
    }
    (new, again)
}

/// The calls that have a result in the record.
struct Answered {
    ids: HashSet<String>,
    /// For each `call_id`: how many calls have a framework id, and how many have none.
    call_ids: HashMap<String, (usize, usize)>,
    /// The parts without a framework id that were found, for each type and `call_id`.
    found: HashMap<(&'static str, String), usize>,
}

impl Answered {
    fn of<'a>(results: impl Iterator<Item = &'a Content>) -> Self {
        let (mut ids, mut call_ids) = (HashSet::new(), HashMap::new());
        for result in results.filter_map(Content::as_function_result) {
            let count: &mut (usize, usize) = call_ids.entry(result.call_id.clone()).or_default();
            match &result.id {
                Some(id) if ids.insert(id.clone()) => count.0 += 1,
                Some(_) => {}
                None => count.1 += 1,
            }
        }
        Self {
            ids,
            call_ids,
            found: HashMap::new(),
        }
    }

    /// True for a part about one of these calls. A provider can use a `call_id` again, so the framework id decides when both sides have
    /// one. Without it, each call of the record stands for one part of each type.
    fn has(&mut self, content: &Content) -> bool {
        let Some((type_name, id, call_id)) = answered_call(content) else {
            return false;
        };
        if id.is_some_and(|id| self.ids.contains(id)) {
            return true;
        }
        let Some((with_id, without_id)) = self.call_ids.get(call_id) else {
            return false;
        };
        let most = if id.is_some() {
            *without_id
        } else {
            with_id + without_id
        };
        let key = (type_name, call_id.to_owned());
        let found = self.found.entry(key).or_default();
        *found += 1;
        *found <= most
    }
}

/// The type of a part, and the ids of the call that it is about.
fn answered_call(content: &Content) -> Option<(&'static str, Option<&str>, &str)> {
    match &content.kind {
        ContentKind::FunctionResult(result) => {
            Some(("result", result.id.as_deref(), &result.call_id))
        }
        ContentKind::FunctionCall(call) => Some(("call", call.id.as_deref(), &call.call_id)),
        ContentKind::ApprovalResponse(response) => {
            let call = response.function_call.as_ref()?.as_function_call()?;
            Some(("decision", call.id.as_deref(), &call.call_id))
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

/// The same as [`run_saved`], for a run whose save waited behind a [`SaveGate`](crate::SaveGate). Other runs of the session can wait there
/// too, and each one takes only its own results out of the record.
///
/// # Errors
///
/// The record in the session is damaged.
pub fn held_run_saved<'a>(
    session: &Session,
    messages: impl IntoIterator<Item = &'a Message>,
) -> Result<()> {
    settlement::forget_runs(session, messages)?;
    settlement::drop_empty(session)
}
