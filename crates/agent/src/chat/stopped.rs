//! A run that a person stopped, or whose reader went away, when the agent keeps such runs.
//!
//! Only the outermost stream knows that the reader went away. A middleware can drop an answer too, because it refused it or tries
//! again, and then nothing of that answer may stay.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{AgentResponse, Error, Message, Result};
use agent_framework_core::{FinishedTurn, RunLease, Session};
use agent_framework_engine::{StoppedRun, run_saved, stopped_messages};

use super::finish::Save;
use crate::{HistoryMode, SavedPart};

/// Says for one run whether the question and the half answer stay when somebody stops it. It is a value of the run, and it wins over
/// [`ChatAgentBuilder::save_stopped_runs`](crate::ChatAgentBuilder::save_stopped_runs).
///
/// ```
/// use agent_framework_agent::{ChatAgent, SaveStoppedRuns};
/// use agent_framework_core::{AgentExt, Session, types::Result};
///
/// # async fn example(agent: ChatAgent, session: Session) -> Result<()> {
/// agent.run("Hello").session(&session).value(SaveStoppedRuns(true)).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SaveStoppedRuns(pub bool);

/// The note about the last try of the run.
#[derive(Clone, Default)]
pub(super) struct LastTry(Arc<Mutex<Option<StoppedRun>>>);

impl LastTry {
    pub(super) fn set(&self, run: StoppedRun) {
        *self.lock() = Some(run);
    }

    /// The try is over, or its answer is not the one that the reader gets.
    pub(super) fn forget(&self) {
        let run = self.lock().clone();
        if let Some(run) = run {
            run.forget();
        }
    }

    /// Forgets a note from before the stop. At that time the reader was still there, so a middleware left the answer.
    fn forget_older(&self) {
        let run = self.lock().clone();
        if let Some(run) = run {
            run.forget_older();
        }
    }

    fn is_set(&self) -> bool {
        self.lock().is_some()
    }

    fn write(&self) {
        let run = self.lock().take();
        if let Some(run) = run {
            run.write();
        }
    }

    fn lock(&self) -> MutexGuard<'_, Option<StoppedRun>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Says for middleware whether the agent keeps the question when a person stops the run. It is in the metadata of the
/// [`AgentContext`](agent_framework_core::AgentContext).
///
/// A middleware that keeps input itself must not keep the same question: the model would get it two times.
#[derive(Clone)]
pub struct KeptQuestion(LastTry);

impl KeptQuestion {
    pub(super) fn new(last: LastTry) -> Self {
        Self(last)
    }

    /// True from the moment when the agent has the question, if it keeps stopped runs. After an error the question does not stay.
    #[must_use]
    pub fn stays_after_stop(&self) -> bool {
        self.0.is_set()
    }
}

impl std::fmt::Debug for KeptQuestion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("KeptQuestion")
            .field(&self.stays_after_stop())
            .finish()
    }
}

/// Belongs to the outermost stream, and is dropped after everything inside of it. Without [`end`](Self::end), the reader went away.
pub(super) struct Reader(Option<LastTry>);

impl Reader {
    pub(super) fn new(last: LastTry) -> Self {
        Self(Some(last))
    }

    /// The run came to its end. `is_stopped`: because a person stopped it.
    pub(super) fn end(mut self, is_stopped: bool) {
        if let Some(last) = self.0.take() {
            if is_stopped {
                last.write();
            } else {
                last.forget();
            }
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if let Some(last) = self.0.take() {
            last.write();
        }
    }
}

/// Dropped directly before the reply of the run. A note that is there already is about an answer that a middleware left before.
pub(super) struct LeftBefore<'a>(pub(super) &'a LastTry);

impl Drop for LeftBefore<'_> {
    fn drop(&mut self) {
        self.0.forget_older();
    }
}

/// The right to run on the session. When the run leaves a note, the session stays busy until the note is in it.
pub(super) struct Lease {
    own: Option<RunLease>,
    stopped: Option<StoppedRun>,
}

impl Lease {
    pub(super) fn new(own: Option<RunLease>) -> Self {
        Self { own, stopped: None }
    }

    pub(super) fn keep_for(&mut self, stopped: StoppedRun) {
        self.stopped = Some(stopped);
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some((stopped, own)) = self.stopped.take().zip(self.own.take()) {
            stopped.hold(own);
        }
    }
}

/// The question, until the loop has it. When it is dropped before, the question stays.
pub(super) struct Question(Option<(StoppedRun, Session, Vec<Message>)>);

impl Question {
    pub(super) fn new(run: StoppedRun, session: Session, input: Vec<Message>) -> Self {
        Self(Some((run, session, input)))
    }

    /// The loop has the question now.
    pub(super) fn give(mut self) {
        self.0 = None;
    }
}

impl Drop for Question {
    fn drop(&mut self) {
        if let Some((run, session, input)) = self.0.take() {
            run.keep_question(&session, &input);
        }
    }
}

/// A complete run, until its history is saved. When it is dropped before, the next run saves it.
pub(super) struct Unsaved(Option<(StoppedRun, Arc<FinishedTurn>)>);

impl Unsaved {
    pub(super) fn new(run: Option<StoppedRun>, turn: &Arc<FinishedTurn>) -> Self {
        Self(run.map(|run| (run, Arc::clone(turn))))
    }

    /// The save ended, with or without an error.
    pub(super) fn end(mut self) {
        self.0 = None;
    }
}

impl Drop for Unsaved {
    fn drop(&mut self) {
        if let Some((run, turn)) = self.0.take() {
            let messages = turn.answer.messages.clone();
            run.keep_all(&turn.session, turn.input.clone(), messages);
        }
    }
}

impl Save {
    /// A person stopped the run. The session gets the question and the answer first, and then the providers and the history get them.
    /// When that fails, the next run saves them.
    ///
    /// Without something to keep, the providers hear of the `failure`.
    pub(super) async fn after_stop(self, failure: &Error) {
        let is_kept = self.stopped.as_ref().is_some_and(StoppedRun::write);
        if !is_kept {
            return self.providers.run_failed(self.turn, failure).await;
        }
        if let Err(error) = self.save_stopped(failure).await {
            tracing::warn!(error = %log_text(&error), "The history of a stopped run could not be saved. The next run saves it.");
        }
    }

    async fn save_stopped(mut self, failure: &Error) -> Result<()> {
        let Some(messages) = stopped_messages(&self.turn.session)? else {
            self.providers.run_failed(self.turn, failure).await;
            return Ok(());
        };
        let has_calls = self.calls.as_ref().is_some_and(|calls| calls.has_saved());
        let mode = if self.mode == HistoryMode::EachCall && !has_calls {
            HistoryMode::AtEnd
        } else {
            self.mode
        };
        let turn = self.turn.finish(AgentResponse {
            messages,
            ..AgentResponse::default()
        });
        let (providers, end, calls) = (self.providers, self.end, self.calls);
        let work = async move {
            let messages = turn.context.iter().flat_map(|(_, messages)| messages);
            let messages = messages.chain(&turn.input).chain(&turn.answer.messages);
            let input_saved = || run_saved(&turn.session, messages.clone());
            if mode == HistoryMode::EachCall {
                // The history has the calls before, and with them the input.
                let answer = turn.answer.messages.as_slice();
                let part = SavedPart {
                    context: &[],
                    input: &[],
                    answer: calls.as_ref().map_or(answer, |calls| calls.unsaved(answer)),
                };
                let saved = providers.save_histories(&turn.session, part, &input_saved);
                saved.await?;
            }
            providers.after_run(&turn, mode, end, &input_saved).await?;
            run_saved(&turn.session, [])
        };
        match self.gate.take() {
            Some(gate) => gate.save(work).await,
            None => work.await,
        }
    }
}
