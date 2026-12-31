//! What a Magentic workflow shows, asks and remembers.

use std::sync::Arc;

use agent_framework_core::types::Message;
use serde::{Deserialize, Serialize};

use super::ledger::MagenticProgressLedger;
use crate::TeamMember;
use crate::conversation::shared;
use crate::team::data_types;

/// What a manager knows about the task.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MagenticContext {
    /// The text of the task.
    pub task: String,
    /// The task, the plan, the instructions and the answers since the last reset.
    #[serde(with = "shared")]
    pub chat_history: Arc<Vec<Message>>,
    /// The participants, in the order of the program.
    #[serde(skip)]
    pub participants: Arc<[TeamMember]>,
    /// The rounds so far. Each question about the progress is one round.
    pub round_count: usize,
    /// The rounds without progress. Each round with progress takes one away.
    pub stall_count: usize,
    /// How often the team began again.
    pub reset_count: usize,
}

impl MagenticContext {
    /// A new task.
    pub fn new(task: impl Into<String>, participants: impl Into<Arc<[TeamMember]>>) -> Self {
        Self {
            task: task.into(),
            participants: participants.into(),
            ..Self::default()
        }
    }

    /// Adds messages to the history.
    pub fn add(&mut self, messages: impl IntoIterator<Item = Message>) {
        Arc::make_mut(&mut self.chat_history).extend(messages);
    }

    /// Clears the history and the rounds without progress. The task and the number of rounds stay.
    pub fn reset(&mut self) {
        self.chat_history = Arc::default();
        self.stall_count = 0;
        self.reset_count += 1;
    }
}

/// Tells a participant to forget everything: the team begins again with a new plan. Agents take it by themselves. An executor of your own
/// gets it when it has a handler for it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MagenticResetSignal {}

/// The name of the event with a [`MagenticOrchestratorEvent`].
pub const MAGENTIC_ORCHESTRATOR_EVENT: &str = "magentic_orchestrator";

/// The data of the event `magentic_orchestrator`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event_type", content = "content", rename_all = "snake_case")]
#[non_exhaustive]
pub enum MagenticOrchestratorEvent {
    /// The first plan.
    PlanCreated(Message),
    /// A better plan, after a reset or a review.
    Replanned(Message),
    /// What the manager thinks about the progress.
    ProgressLedgerUpdated(MagenticProgressLedger),
}

/// Asks a person about a plan. The answer is a [`MagenticPlanReviewResponse`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct MagenticPlanReviewRequest {
    /// The plan.
    pub plan: Message,
    /// What the manager thought last. The first plan has none.
    #[serde(default)]
    pub current_progress: Option<MagenticProgressLedger>,
    /// True when the team made no progress and needs this new plan.
    #[serde(default)]
    pub is_stalled: bool,
}

impl MagenticPlanReviewRequest {
    /// A plan for a person.
    #[must_use]
    pub fn new(
        plan: Message,
        current_progress: Option<MagenticProgressLedger>,
        is_stalled: bool,
    ) -> Self {
        Self {
            plan,
            current_progress,
            is_stalled,
        }
    }

    /// The plan is good.
    #[must_use]
    pub const fn approve(&self) -> MagenticPlanReviewResponse {
        MagenticPlanReviewResponse::approve()
    }

    /// The manager must make a better plan with this message.
    pub fn revise(&self, message: impl Into<Message>) -> MagenticPlanReviewResponse {
        MagenticPlanReviewResponse::revise([message])
    }
}

/// The answer of a person to a plan.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MagenticPlanReviewResponse {
    /// What the manager must change. Without any message, the plan is good. They are messages of a user, whatever their role says.
    pub review: Vec<Message>,
}

impl MagenticPlanReviewResponse {
    /// The plan is good.
    #[must_use]
    pub const fn approve() -> Self {
        Self { review: Vec::new() }
    }

    /// The manager must make a better plan with these messages. A text is a message of a person.
    pub fn revise<M: Into<Message>>(messages: impl IntoIterator<Item = M>) -> Self {
        Self {
            review: messages.into_iter().map(Into::into).collect(),
        }
    }
}

data_types! {
    MagenticResetSignal => "magentic_reset_signal"
    MagenticOrchestratorEvent => "magentic_orchestrator_event"
    MagenticPlanReviewRequest => "magentic_plan_review_request"
    MagenticPlanReviewResponse => "magentic_plan_review_response"
}
