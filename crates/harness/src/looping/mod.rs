//! Runs an agent again until its work is done.
//!
//! [`AgentLoop`] is middleware around the run. After each round it asks its conditions. When one of them wants another round, the agent
//! runs again with a new input: a text that tells it to go on, what the condition says, or what the program gives.
//!
//! Conditions that are ready:
//!
//! - a function of the program: `|round: &LoopRound| !round.answer.text().contains("DONE")`, or one that waits, with [`ask`],
//! - [`Judge`]: another model says whether the request has its answer,
//! - [`CompletionMarker`]: the agent writes a word when it is done,
//! - [`TodosRemaining`]: the todo list has open items,
//! - [`BackgroundTasksRunning`]: a background agent still works.
//!
//! A loop always has an end: 10 rounds, or 5 with a judge, if the program does not set another number. A [`LoopBudget`] also limits the
//! tokens, the cost and the time.

mod budget;
mod judge;
mod meter;
mod ready;
mod restore;
mod round;
mod run;

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    AgentContext, BoxFuture, IntoMessages, Middleware, MiddlewareFuture, Next,
};

pub use budget::{LoopBudget, Prices, Pricing};
pub use judge::{Judge, JudgeVerdict};
pub use meter::LoopReport;
pub use ready::{BackgroundTasksRunning, CompletionMarker, TodosRemaining};
pub use round::{Decision, IntoDecision, LoopCondition, LoopRound, ask};

use crate::rounds::Rounds;

/// The property of an answer that says why the loop ended.
pub const EXIT_REASON: &str = "loop_exit_reason";
/// The property of an answer with a [`LoopReport`].
pub const BUDGET_REPORT: &str = "loop_budget";
/// The reason when the time was over.
const TIME_OVER: &str = "time_budget_exceeded";
/// The reason after the last round that is allowed.
const LAST_ROUND: &str = "iteration_cap_reached";

/// The input of a later round when nobody gives another one.
pub const GO_ON: &str = "Continue working on the task. If it is complete, say so.";

const MAX_ROUNDS: u32 = 10;
const MAX_JUDGED_ROUNDS: u32 = 5;

/// A function of the program that looks at a round.
type Callback<T> =
    Arc<dyn for<'a> Fn(&'a LoopRound) -> BoxFuture<'a, Result<T>> + Send + Sync + 'static>;

/// Agent middleware that runs the agent again until a condition says stop.
///
/// Put it around all other middleware: then approvals that a rule gives, and rounds of other middleware, are a part of one round. The
/// loop always ends when the answer waits for the caller, for example for an approval.
///
/// ```
/// use agent_framework_core::MiddlewareSet;
/// use agent_framework_harness::looping::{AgentLoop, LoopRound};
///
/// let agent_loop = AgentLoop::new(|round: &LoopRound| !round.answer.text().contains("DONE")).max_rounds(3);
/// let middleware = MiddlewareSet::new().with_agent(agent_loop);
/// ```
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each one is a setting of its own"
)]
pub struct AgentLoop {
    conditions: Vec<Arc<dyn LoopCondition>>,
    max_rounds: Option<u32>,
    next_input: Option<Callback<Option<Vec<Message>>>>,
    progress: Option<Callback<Option<String>>>,
    shows_progress: bool,
    is_fresh: bool,
    is_only_last: bool,
    counts_all_rounds: bool,
    hides_input: bool,
    input_author: Option<String>,
    instructions: Vec<String>,
    budget: Option<LoopBudget>,
}

impl AgentLoop {
    /// A loop with this condition and at most 10 rounds.
    #[must_use]
    pub fn new(condition: impl LoopCondition + 'static) -> Self {
        Self {
            conditions: Vec::new(),
            max_rounds: Some(MAX_ROUNDS),
            next_input: None,
            progress: None,
            shows_progress: true,
            is_fresh: false,
            is_only_last: false,
            counts_all_rounds: false,
            hides_input: false,
            input_author: None,
            instructions: Vec::new(),
            budget: None,
        }
        .or_while(condition)
    }

    /// A loop until another model says that the request has its answer, with at most 5 rounds.
    #[must_use]
    pub fn judged_by(judge: Judge) -> Self {
        Self::new(judge).max_rounds(MAX_JUDGED_ROUNDS)
    }

    /// Adds a condition. They are asked in their order, and the first one that wants another round decides.
    #[must_use]
    pub fn or_while(mut self, condition: impl LoopCondition + 'static) -> Self {
        self.instructions.extend(condition.instructions());
        self.conditions.push(Arc::new(condition));
        self
    }

    /// Sets the largest number of rounds. `None` means no limit: then only the conditions and the budget end the loop. With 0 each run
    /// is an error.
    #[must_use]
    pub fn max_rounds(mut self, rounds: impl Into<Option<u32>>) -> Self {
        self.max_rounds = rounds.into();
        self
    }

    /// The largest number of rounds.
    #[must_use]
    pub fn round_limit(&self) -> Option<u32> {
        self.max_rounds
    }

    /// Sets a function for the input of the next round. `None` sends the input of this round again. In a fresh context there is no such
    /// second time, so it means the usual text.
    #[must_use]
    pub fn next_input<M: IntoMessages>(
        mut self,
        next: impl Fn(&LoopRound) -> Option<M> + Send + Sync + 'static,
    ) -> Self {
        self.next_input = Some(Arc::new(move |round| {
            let input = next(round).map(IntoMessages::into_messages);
            Box::pin(std::future::ready(Ok(input)))
        }));
        self
    }

    /// The same for a function that waits or that can fail.
    #[must_use]
    pub fn next_input_async<F, B>(mut self, next: F) -> Self
    where
        F: Fn(LoopRound) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Option<Vec<Message>>>> + Send + 'static,
    {
        self.next_input = Some(Arc::new(move |round| Box::pin(next(round.clone()))));
        self
    }

    /// Sets a function for the note of a round. Without it, the note is the text of the answer. `None` makes no note.
    #[must_use]
    pub fn progress(
        mut self,
        note: impl Fn(&LoopRound) -> Option<String> + Send + Sync + 'static,
    ) -> Self {
        self.progress = Some(Arc::new(move |round| {
            Box::pin(std::future::ready(Ok(note(round))))
        }));
        self
    }

    /// The same for a function that waits or that can fail.
    #[must_use]
    pub fn progress_async<F, B>(mut self, note: F) -> Self
    where
        F: Fn(LoopRound) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Option<String>>> + Send + 'static,
    {
        self.progress = Some(Arc::new(move |round| Box::pin(note(round.clone()))));
        self
    }

    /// The model does not get the notes. The callbacks still see them.
    ///
    /// Else the next input begins with them: only the last one when a session keeps the conversation, and all of them in a fresh context
    /// or without a session.
    #[must_use]
    pub fn hide_progress(mut self) -> Self {
        self.shows_progress = false;
        self
    }

    /// Each round begins with the first input and the notes, not with the conversation of the rounds before it. The session goes back to
    /// what it was before the loop. After the loop it has the last round.
    ///
    /// Tools that work, late messages of a person and results that the model did not get yet stay.
    #[must_use]
    pub fn fresh_context(mut self) -> Self {
        self.is_fresh = true;
        self
    }

    /// Gives only the answer of the last round, with its own token counts. A stream always ends with this answer, because its reader saw
    /// the others already.
    #[must_use]
    pub fn only_last_answer(mut self) -> Self {
        self.is_only_last = true;
        self
    }

    /// The token counts of the answer are always the ones of all rounds, also when it has only the messages of the last one.
    #[must_use]
    pub fn count_all_rounds(mut self) -> Self {
        self.counts_all_rounds = true;
        self
    }

    /// The caller does not see the messages that the loop writes.
    #[must_use]
    pub fn hide_input(mut self) -> Self {
        self.hides_input = true;
        self
    }

    /// Sets the author of the messages that the loop writes. So a program can tell them from the ones of a person.
    #[must_use]
    pub fn input_author(mut self, name: impl Into<String>) -> Self {
        self.input_author = Some(name.into());
        self
    }

    /// Adds a system message before the first input. It stays in a fresh context too.
    #[must_use]
    pub fn instructions(mut self, text: impl Into<String>) -> Self {
        self.instructions.push(text.into());
        self
    }

    /// Limits the tokens, the cost and the time.
    #[must_use]
    pub fn budget(mut self, budget: LoopBudget) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Looks for settings that cannot work. Each run does it too.
    ///
    /// # Errors
    ///
    /// The number of rounds is 0, a condition cannot work, or the budget has a value that is not a limit.
    pub fn check(&self) -> Result<()> {
        if self.max_rounds == Some(0) {
            let text = "max_rounds must be None or a positive integer (>= 1).";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        for condition in &self.conditions {
            condition.check()?;
        }
        self.budget.as_ref().map_or(Ok(()), LoopBudget::check)
    }
}

impl Middleware<AgentContext> for AgentLoop {
    fn handle<'a>(
        &'a self,
        context: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        Box::pin(async move {
            self.check()?;
            let agent_loop = self.clone();
            Rounds::start(context, &next, move |rounds| run::run(agent_loop, rounds)).await
        })
    }
}
