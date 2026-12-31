//! What a loop asks after each round, and what its callbacks see.

use agent_framework_core::types::{AgentResponse, JsonMap, Message, Result};
use agent_framework_core::{AgentInfo, BoxFuture, IntoMessages, Session};
use serde_json::Value;

use super::EXIT_REASON;

/// One round that ended, as the callbacks of a loop see it.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct LoopRound {
    /// How many rounds ended so far. The first one is 1.
    pub number: u32,
    /// The answer of this round.
    pub answer: AgentResponse,
    /// The input of this round.
    pub input: Vec<Message>,
    /// The input of the first round.
    pub original_input: Vec<Message>,
    /// The session, if the caller gave one.
    pub session: Option<Session>,
    /// The agent that runs.
    pub agent: AgentInfo,
    /// The notes of the rounds, the oldest first. The note of this round comes after the decision.
    pub progress: Vec<String>,
    /// What the condition said about this round. It is there after the decision.
    pub feedback: Option<String>,
}

impl LoopRound {
    /// A round before the first one, for example to test a condition.
    #[must_use]
    pub fn new(agent: AgentInfo, session: Option<Session>) -> Self {
        Self {
            number: 0,
            answer: AgentResponse::default(),
            input: Vec::new(),
            original_input: Vec::new(),
            session,
            agent,
            progress: Vec::new(),
            feedback: None,
        }
    }
}

/// Whether there is another round, and what it should know.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decision {
    pub(super) goes_on: bool,
    pub(super) feedback: Option<String>,
    pub(super) input: Option<Vec<Message>>,
    pub(super) properties: JsonMap,
}

impl Decision {
    /// Another round.
    #[must_use]
    pub fn go_on() -> Self {
        Self {
            goes_on: true,
            ..Self::default()
        }
    }

    /// The loop ends.
    #[must_use]
    pub fn stop() -> Self {
        Self::default()
    }

    /// Tells the other callbacks why. The model does not see it. An empty text says nothing.
    #[must_use]
    pub fn with_feedback(mut self, feedback: impl Into<String>) -> Self {
        self.feedback = Some(feedback.into()).filter(|text| !text.trim().is_empty());
        self
    }

    /// The input of the next round, when the loop has no function of its own for it.
    #[must_use]
    pub fn with_input(mut self, input: impl IntoMessages) -> Self {
        self.input = Some(input.into_messages());
        self
    }

    /// Adds a property to the answer.
    #[must_use]
    pub fn with_property(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.properties.insert(name.into(), value.into());
        self
    }

    /// Says in the property `loop_exit_reason` of the answer why the loop ended.
    #[must_use]
    pub fn because(self, reason: impl Into<String>) -> Self {
        self.with_property(EXIT_REASON, reason.into())
    }

    /// True when there is another round.
    #[must_use]
    pub fn goes_on(&self) -> bool {
        self.goes_on
    }

    /// Why.
    #[must_use]
    pub fn feedback(&self) -> Option<&str> {
        self.feedback.as_deref()
    }

    /// The input of the next round.
    #[must_use]
    pub fn input(&self) -> Option<&[Message]> {
        self.input.as_deref()
    }
}

impl From<bool> for Decision {
    fn from(goes_on: bool) -> Self {
        Self {
            goes_on,
            ..Self::default()
        }
    }
}

/// What a condition of the program can give: `bool`, `bool` with a feedback, a [`Decision`], or one of them in a `Result`.
pub trait IntoDecision {
    /// Converts the value.
    ///
    /// # Errors
    ///
    /// The condition failed. The run fails with this error.
    fn into_decision(self) -> Result<Decision>;
}

impl IntoDecision for Decision {
    fn into_decision(self) -> Result<Decision> {
        Ok(self)
    }
}

impl IntoDecision for bool {
    fn into_decision(self) -> Result<Decision> {
        Ok(self.into())
    }
}

impl IntoDecision for (bool, Option<String>) {
    fn into_decision(self) -> Result<Decision> {
        let decision = Decision::from(self.0);
        Ok(match self.1 {
            Some(feedback) => decision.with_feedback(feedback),
            None => decision,
        })
    }
}

impl<D: IntoDecision> IntoDecision for Result<D> {
    fn into_decision(self) -> Result<Decision> {
        self?.into_decision()
    }
}

/// Says after each round whether there is another one.
///
/// A function `|round: &LoopRound| …` is a condition. For one that waits, use [`ask`].
pub trait LoopCondition: Send + Sync {
    /// Looks at the round that ended.
    fn decide<'a>(&'a self, round: &'a LoopRound) -> BoxFuture<'a, Result<Decision>>;

    /// What the agent must know from the first round on. It becomes a system message before the input.
    fn instructions(&self) -> Option<String> {
        None
    }

    /// Looks for settings that cannot work. The loop asks before its first round.
    ///
    /// # Errors
    ///
    /// The condition could never do its work.
    fn check(&self) -> Result<()> {
        Ok(())
    }

    /// The keys of a session that stay as they are when a fresh context takes the session back. They are for facts that a new context does
    /// not change, for example work that still goes on.
    fn live_keys(&self) -> Vec<String> {
        Vec::new()
    }
}

impl<F, D> LoopCondition for F
where
    F: Fn(&LoopRound) -> D + Send + Sync,
    D: IntoDecision,
{
    fn decide<'a>(&'a self, round: &'a LoopRound) -> BoxFuture<'a, Result<Decision>> {
        let decision = self(round).into_decision();
        Box::pin(std::future::ready(decision))
    }
}

/// A condition that waits, for example for another service.
///
/// ```
/// use agent_framework_harness::looping::{AgentLoop, LoopRound, ask};
///
/// async fn is_open(answer: String) -> bool {
///     !answer.contains("DONE")
/// }
///
/// let agent_loop = AgentLoop::new(ask(|round: LoopRound| is_open(round.answer.text())));
/// ```
pub fn ask<F, B, D>(condition: F) -> impl LoopCondition
where
    F: Fn(LoopRound) -> B + Send + Sync,
    B: Future<Output = D> + Send + 'static,
    D: IntoDecision,
{
    Ask(condition)
}

struct Ask<F>(F);

impl<F, B, D> LoopCondition for Ask<F>
where
    F: Fn(LoopRound) -> B + Send + Sync,
    B: Future<Output = D> + Send + 'static,
    D: IntoDecision,
{
    fn decide<'a>(&'a self, round: &'a LoopRound) -> BoxFuture<'a, Result<Decision>> {
        let work = (self.0)(round.clone());
        Box::pin(async move { work.await.into_decision() })
    }
}
