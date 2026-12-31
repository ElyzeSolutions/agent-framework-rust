//! What stays of a run that a person stopped, or whose reader went away.
//!
//! Without a wish of the program, such a run leaves only the results of its tools. With a [`StoppedRun`], the session also gets the
//! question and the part of the answer that was there. A run that asked a person something keeps both in any case: the reader often goes
//! away at the question, and the decision comes in the next run. The entry is the one of a failed run, so the next run finds it, sends it and
//! saves it. It is written without `await`: a reader that drops the stream loses nothing.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Message, Result, Role,
};
use agent_framework_core::{RunLease, Session, StopToken, keys};
use serde_json::Value;

use super::each_call::HeldBack;
use super::{LOCAL_HISTORY_CONVERSATION, cut, open_batch, settlement, taken};
use crate::batch::result::{self, NoResult};
use crate::contents::{is_result, open_calls};

/// The property on each message of a run that somebody stopped. Its value is `true`. .NET uses the same name.
pub const STOPPED_ANSWER: &str = "agent_framework.partial_response_message";

/// Keeps the question and the half answer of a run that ends too early. All copies are the same one.
///
/// A run gives a note to it when it is dropped or stopped. Only the owner knows if a person did that: a middleware can also drop an
/// answer, because it refused it or tries again. So the owner calls [`write`](Self::write) when the reader went away, and
/// [`forget`](Self::forget) in each other case.
#[derive(Clone, Default)]
pub struct StoppedRun(Arc<Shared>);

#[derive(Default)]
struct Shared {
    author: Option<Arc<str>>,
    has_no_answer: bool,
    /// Only a run that asked somebody something stays.
    is_for_questions: bool,
    stop: StopToken,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    note: Option<Note>,
    /// No other run may start before the session has the note.
    lease: Option<RunLease>,
    /// Somebody had stopped the run when the note came.
    is_after_stop: bool,
}

/// What the session gets.
struct Note {
    session: Session,
    /// The input, when no history has it yet.
    input: Vec<Message>,
    messages: Vec<Message>,
    is_marked: bool,
    /// The note has everything, also what the session knows already.
    is_complete: bool,
    /// The run whose late messages are in `messages`.
    late: Option<Weak<()>>,
}

impl StoppedRun {
    /// Keeps the question and the answer. `author` is the name on the messages of the answer. `stop` is the token of the run.
    #[must_use]
    pub fn new(author: Option<Arc<str>>, stop: StopToken) -> Self {
        Self(Arc::new(Shared {
            author,
            stop,
            ..Shared::default()
        }))
    }

    /// Keeps only the question. For a run whose answer still needs the check of a middleware.
    #[must_use]
    pub fn only_question(stop: StopToken) -> Self {
        Self(Arc::new(Shared {
            has_no_answer: true,
            stop,
            ..Shared::default()
        }))
    }

    /// Keeps a run only when it waits for a person or for the host.
    #[must_use]
    pub fn if_waiting(self) -> Self {
        let shared = &*self.0;
        Self(Arc::new(Shared {
            author: shared.author.clone(),
            has_no_answer: shared.has_no_answer,
            is_for_questions: true,
            stop: shared.stop.clone(),
            state: Mutex::default(),
        }))
    }

    /// False when it keeps only a run that waits.
    #[must_use]
    pub fn keeps_each_end(&self) -> bool {
        !self.0.is_for_questions
    }

    /// The run ended before it could ask the model. Answers of a person and results of the caller are not kept: the session still
    /// waits for them. A client cannot say that its message is the answer of a stopped run.
    pub fn keep_question(&self, session: &Session, input: &[Message]) {
        let mut input = without_answers(input.iter().cloned(), true);
        for message in &mut input {
            message.additional_properties.remove(STOPPED_ANSWER);
        }
        self.set(Note {
            session: session.clone(),
            input,
            messages: Vec::new(),
            is_marked: false,
            is_complete: false,
            late: None,
        });
    }

    /// The run is complete, but no history has it yet. `input` is the whole input, with what earlier runs left.
    pub fn keep_all(&self, session: &Session, input: Vec<Message>, messages: Vec<Message>) {
        self.set(Note {
            session: session.clone(),
            input,
            messages,
            is_marked: false,
            is_complete: true,
            late: None,
        });
    }

    /// Holds the session until [`write`](Self::write) or [`forget`](Self::forget), when there is a note for it.
    pub fn hold(&self, lease: RunLease) {
        let mut state = self.lock();
        if state.note.is_some() {
            state.lease = Some(lease);
        }
    }

    /// Writes the note into the session. `true`: there was one.
    pub fn write(&self) -> bool {
        let State { note, lease, .. } = std::mem::take(&mut *self.lock());
        let has_note = note.is_some();
        if let Some(note) = note
            && let Err(error) = note.write(self.0.author.as_deref())
        {
            tracing::error!(error = %log_text(&error), "The question and the answer of a stopped run could not go into the session.");
        }
        drop(lease);
        has_note
    }

    /// Forgets the note.
    pub fn forget(&self) {
        // The session can do work when the lease ends, so the lock is free before.
        let state = std::mem::take(&mut *self.lock());
        drop(state);
    }

    /// Forgets a note that came before somebody stopped the run.
    pub fn forget_older(&self) {
        if !self.lock().is_after_stop {
            self.forget();
        }
    }

    fn set(&self, note: Note) {
        let mut state = self.lock();
        state.note = Some(note);
        state.is_after_stop = is_stopped_by_person(&self.0.stop);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl std::fmt::Debug for StoppedRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoppedRun")
            .field("has_note", &self.lock().note.is_some())
            .finish_non_exhaustive()
    }
}

/// True when a person or the reader stopped the work, and not an error of a layer around it.
#[must_use]
pub fn is_stopped_by_person(stop: &StopToken) -> bool {
    stop.reason().is_some_and(|reason| reason.error().is_none())
}

/// The messages that the last run left, when somebody stopped it. The history gets them behind the input of that run.
///
/// # Errors
///
/// The record in the session is damaged.
pub fn stopped_messages(session: &Session) -> Result<Option<Vec<Message>>> {
    settlement::stopped_messages(session)
}

impl Note {
    fn write(self, author: Option<&str>) -> Result<()> {
        let Self {
            session,
            input,
            messages,
            is_marked,
            is_complete,
            late,
        } = self;
        open_batch::close(&session)?;
        let mark = |message: &mut Message| {
            if message.role != Role::USER && message.author_name.is_none() {
                message.author_name = author.map(str::to_owned);
            }
            if is_marked && message.role != Role::USER {
                let properties = &mut message.additional_properties;
                properties.insert(STOPPED_ANSWER.to_owned(), Value::Bool(true));
            }
        };
        settlement::add_stopped(&session, input, messages, is_complete, mark)?;
        match late {
            Some(owner) => taken::forget_of(&session, &owner),
            None => Ok(()),
        }
    }
}

/// The input without the decisions of a person. `is_early`: also without results, because the run has not looked at them.
fn without_answers(input: impl Iterator<Item = Message>, is_early: bool) -> Vec<Message> {
    let is_answer = |content: &Content| {
        content.as_approval_response().is_some() || is_early && is_result(content)
    };
    let mut kept = Vec::new();
    for mut message in input {
        message.contents.retain(|content| !is_answer(content));
        if !message.contents.is_empty() {
            kept.push(message);
        }
    }
    kept
}

/// What the run made since its last batch.
#[derive(Default)]
enum Made {
    /// The session has everything.
    #[default]
    Nothing,
    /// The answer that comes now.
    Part(Vec<ChatResponseUpdate>),
    /// A complete answer. `is_waiting`: its calls are for somebody else, so they get no result here.
    Whole {
        messages: Vec<Message>,
        is_waiting: bool,
    },
    /// A history has the complete answer already. These are its calls.
    Saved(Vec<Content>),
    /// A history has the complete answer, and the session has its calls.
    Kept,
}

/// The last answer of a run that ends too early.
#[derive(Default)]
struct LastAnswer {
    messages: Vec<Message>,
    /// Its calls that never ran.
    calls: Vec<Content>,
    /// Nothing of the run is missing.
    is_finished: bool,
}

impl Made {
    fn into_answer(self) -> LastAnswer {
        match self {
            Self::Nothing | Self::Kept => LastAnswer::default(),
            Self::Part(updates) => {
                let messages = cut::usable(updates);
                LastAnswer {
                    calls: open_calls(&messages),
                    messages,
                    is_finished: false,
                }
            }
            Self::Whole {
                messages,
                is_waiting,
            } => {
                let calls = if is_waiting {
                    Vec::new()
                } else {
                    open_calls(&messages)
                };
                LastAnswer {
                    is_finished: calls.is_empty(),
                    messages,
                    calls,
                }
            }
            Self::Saved(calls) => LastAnswer {
                is_finished: calls.is_empty(),
                messages: Vec::new(),
                calls,
            },
        }
    }
}

/// The part of a run that watches for its early end.
pub(crate) struct Unfinished {
    run: StoppedRun,
    session: Session,
    late: Weak<()>,
    made: Made,
    /// A history saved the first model call, and with it the input.
    is_input_saved: bool,
    /// The run knows which results and decisions belong to its input.
    is_resolved: bool,
    /// The service has the answer: the caller can go on with it later, or the service keeps the conversation.
    is_at_service: bool,
}

impl Unfinished {
    pub(crate) fn new(run: StoppedRun, session: Session, late: &Arc<()>) -> Self {
        Self {
            run,
            session,
            late: Arc::downgrade(late),
            made: Made::Nothing,
            is_input_saved: false,
            is_resolved: false,
            is_at_service: false,
        }
    }

    /// The input went through the approvals.
    pub(crate) fn resolved(&mut self) {
        self.is_resolved = true;
    }

    /// Directly before the reader gets the update.
    pub(crate) fn see(&mut self, update: &ChatResponseUpdate) {
        self.is_at_service |=
            update.continuation_token.is_some() || is_of_service(update.conversation_id.as_deref());
        if !self.run.keeps_each_end() {
            return;
        }
        match &mut self.made {
            Made::Part(updates) => updates.push(update.clone()),
            made => *made = Made::Part(vec![update.clone()]),
        }
    }

    /// The model gave its whole answer.
    pub(crate) fn see_whole(&mut self, response: &ChatResponse) {
        self.is_at_service = response.continuation_token.is_some()
            || is_of_service(response.conversation_id.as_deref());
        if response.conversation_id.as_deref() == Some(LOCAL_HISTORY_CONVERSATION) {
            let held = response.raw.get::<HeldBack>();
            self.is_input_saved = held.is_none_or(HeldBack::is_saved);
            self.made = Made::Saved(open_calls(&response.messages));
        } else if self.run.keeps_each_end() {
            self.made = Made::Whole {
                messages: response.messages.clone(),
                is_waiting: false,
            };
        }
    }

    /// The calls of the answer wait for a person or for the caller.
    pub(crate) fn see_waiting(&mut self, response: &ChatResponse) {
        // With a result, the record of the session has the batch already.
        let messages = response.messages.iter();
        let mut contents = messages.flat_map(|message| &message.contents);
        let is_known =
            self.is_input_saved || contents.any(|content| content.as_function_result().is_some());
        let messages = if is_known {
            Vec::new()
        } else {
            response.messages.clone()
        };
        self.made = Made::Whole {
            messages,
            is_waiting: true,
        };
    }

    /// The session has the calls now, and a history has the answer.
    pub(super) fn kept_calls(&mut self) {
        self.made = Made::Kept;
    }

    /// The session has the answer now.
    pub(super) fn recorded(&mut self) {
        self.made = Made::Nothing;
    }

    /// The run ends too early.
    fn note(&mut self, input: impl Iterator<Item = Message>, mut messages: Vec<Message>) {
        let is_waiting = matches!(
            self.made,
            Made::Whole {
                is_waiting: true,
                ..
            }
        );
        if self.is_at_service || !(is_waiting || self.run.keeps_each_end()) {
            return;
        }
        let has_late = !messages.is_empty();
        let mut is_marked = true;
        // The open batch has the answer and the late messages.
        if self.session.contains(keys::OPEN_BATCH) {
            messages.clear();
        } else if !self.run.0.has_no_answer {
            let answer = std::mem::take(&mut self.made).into_answer();
            is_marked = !answer.is_finished;
            messages.extend(answer.messages);
            let calls = answer.calls.iter();
            let results = calls.map(|call| result::none(call, NoResult::NotStarted));
            let results: Vec<Content> = results.collect();
            if !results.is_empty() {
                messages.push(Message::tool(results));
            }
        }
        let input = if self.is_input_saved {
            Vec::new()
        } else {
            without_answers(input, !self.is_resolved)
        };
        self.run.set(Note {
            session: self.session.clone(),
            input,
            messages,
            is_marked,
            is_complete: false,
            late: has_late.then(|| Weak::clone(&self.late)),
        });
    }
}

/// True for the id of a conversation that a service keeps.
fn is_of_service(id: Option<&str>) -> bool {
    id.is_some_and(|id| id != LOCAL_HISTORY_CONVERSATION)
}

impl super::Kept {
    /// The run ended in order. `is_stopped`: somebody stopped it. Else the caller has the answer, or can send the same input again.
    pub(crate) fn end(&mut self, is_stopped: bool) {
        if is_stopped {
            self.leave();
        }
        self.unfinished = None;
    }

    /// Gives the note about a run that did not come to its end.
    fn leave(&mut self) {
        let Some(mut unfinished) = self.unfinished.take() else {
            return;
        };
        let late = std::mem::take(&mut self.late);
        let input: Vec<Message> = self.messages().cloned().collect();
        unfinished.note(input.into_iter(), late);
    }
}

impl Drop for super::Kept {
    fn drop(&mut self) {
        self.leave();
    }
}
