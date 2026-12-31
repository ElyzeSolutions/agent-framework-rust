//! A turn that waits behind a gate, as the history of the runs that come after it.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::types::Message;
use agent_framework_core::{FinishedTurn, Session};

use super::answer::HeldAnswer;
use super::each_call::NamedMessages;

/// The messages of a run or of a model call whose save waits behind a [`SaveGate`](super::SaveGate). All copies are the same turn.
///
/// No history has them yet, and the next run behind the same gate needs them: for that run they are history. When the check says no,
/// they are gone with their save.
#[derive(Clone)]
pub struct HeldTurn(Arc<Inner>);

struct Inner {
    turn: Arc<FinishedTurn>,
    answer: Option<HeldAnswer>,
    is_left_out: AtomicBool,
}

impl HeldTurn {
    /// A turn with everything that its save gives to the histories. `answer` is what the check can change. `None`: the save has no
    /// answer.
    #[must_use]
    pub fn new(turn: Arc<FinishedTurn>, answer: Option<HeldAnswer>) -> Self {
        Self(Arc::new(Inner {
            turn,
            answer,
            is_left_out: AtomicBool::new(false),
        }))
    }

    /// True when the turn belongs to this session.
    #[must_use]
    pub fn is_of(&self, session: &Session) -> bool {
        self.0.turn.session == *session
    }

    /// The messages of the context providers.
    #[must_use]
    pub fn context(&self) -> &[NamedMessages] {
        &self.0.turn.context
    }

    /// The new messages of the caller, or the results of tools.
    #[must_use]
    pub fn input(&self) -> &[Message] {
        &self.0.turn.input
    }

    /// The answer as it is now: a check inside can have changed it.
    #[must_use]
    pub fn answer(&self) -> Vec<Message> {
        let changed = self.held().and_then(HeldAnswer::changed);
        changed.unwrap_or_else(|| self.0.turn.answer.messages.clone())
    }

    /// The question of the caller, for a run that starts while these turns wait: what the session keeps as its input when it ends too
    /// early. A middleware made the input of that run, often with the text of an answer that nobody allowed yet.
    ///
    /// It is empty when the session has the question already, with the results of a tool. `None`: no turn waits, so the input of the run
    /// is the question.
    #[must_use]
    pub fn question_of(waiting: &[Self]) -> Option<Vec<Message>> {
        let first = waiting.first()?;
        let is_kept = waiting.iter().any(Self::has_results);
        let question = if is_kept { &[] } else { first.input() };
        Some(question.to_vec())
    }

    fn has_results(&self) -> bool {
        let messages = self.input().iter().chain(&self.0.turn.answer.messages);
        let mut contents = messages.flat_map(|message| &message.contents);
        contents.any(|content| content.as_function_result().is_some())
    }

    /// True after [`SaveGate::leave_out`](super::SaveGate::leave_out): the session went back to a state before this turn. So a history in
    /// the session does not get it, and a later run does not find it there.
    #[must_use]
    pub fn is_left_out(&self) -> bool {
        self.0.is_left_out.load(Ordering::Acquire)
    }

    pub(super) fn leave_out(&self) {
        self.0.is_left_out.store(true, Ordering::Release);
    }

    pub(super) fn held(&self) -> Option<&HeldAnswer> {
        self.0.answer.as_ref()
    }

    /// Everything as the run made it.
    pub(super) fn messages(&self) -> impl Iterator<Item = &Message> {
        let turn = &self.0.turn;
        let context = turn.context.iter().flat_map(|(_, messages)| messages);
        context.chain(&turn.input).chain(&turn.answer.messages)
    }
}

/// Without the messages: they wait because perhaps nobody may read them.
impl fmt::Debug for HeldTurn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HeldTurn")
            .field("session", &self.0.turn.session)
            .field("answer", &self.0.answer)
            .field("is_left_out", &self.is_left_out())
            .finish_non_exhaustive()
    }
}
