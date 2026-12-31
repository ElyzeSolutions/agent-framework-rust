//! One participant after the other.

use std::sync::Arc;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::{Message, Result};
use agent_framework_workflows::{AgentExecutor, Context, Executor, HistoryKeeper, Workflow};

use crate::approval::{AgentApproval, Approvals, approval_settings};
use crate::input::on_input;
use crate::participant::{self, Participant};
use crate::settings::{Settings, Usual, shared_settings};

/// Builds a workflow in which the participants work one after the other on the same conversation.
///
/// Each agent gets the conversation so far and adds its answer. An executor of your own gets the
/// [`AgentExecutorResponse`](agent_framework_workflows::AgentExecutorResponse) of the agent before it, or the messages when it is the
/// first one. The last participant gives the output of the workflow. An executor in the last place must yield it itself, as an
/// [`AgentResponse`](agent_framework_core::types::AgentResponse).
#[derive(Clone)]
#[must_use = "`build` makes the workflow"]
pub struct SequentialBuilder {
    participants: Vec<Participant>,
    settings: Settings,
    approvals: Approvals,
    last_answer_only: bool,
    user_turn_last: bool,
}

shared_settings!(SequentialBuilder);
approval_settings!(SequentialBuilder);

impl SequentialBuilder {
    /// Starts with the participants, in their order.
    pub fn new<P: Into<Participant>>(participants: impl IntoIterator<Item = P>) -> Self {
        Self {
            participants: participants.into_iter().map(Into::into).collect(),
            settings: Settings::default(),
            approvals: Approvals::None,
            last_answer_only: false,
            user_turn_last: false,
        }
    }

    /// Each agent gets only the answer of the participant before it, and not the whole conversation.
    pub const fn last_answer_only(mut self) -> Self {
        self.last_answer_only = true;
        self
    }

    /// Adds a short user message for an agent whose messages end with the answer of another agent. Some model services need it. See
    /// [`AgentExecutor::user_turn_last`].
    pub const fn user_turn_last(mut self) -> Self {
        self.user_turn_last = true;
        self
    }

    fn executor(&self, participant: &Participant, is_last: bool) -> Result<Executor> {
        let agent = match participant {
            Participant::Executor(executor) => return Ok(executor.clone()),
            Participant::Agent(agent) => agent,
        };
        if self.approvals.has(agent) {
            let mut executor = AgentApproval::new(Arc::clone(agent));
            if self.last_answer_only {
                executor = executor.last_answer_only();
            }
            if self.user_turn_last {
                executor = executor.user_turn_last();
            }
            if is_last {
                executor = executor.direct_output();
            }
            return executor.build();
        }
        let mut executor = AgentExecutor::new(Arc::clone(agent));
        if self.last_answer_only {
            executor = executor.last_answer_only();
        }
        if self.user_turn_last {
            executor = executor.user_turn_last();
        }
        executor.build()
    }

    /// Makes the workflow. Each call makes a new one, and its agents start with new sessions.
    ///
    /// # Errors
    ///
    /// There are no participants, one is there two times, a setting names a participant that is not there, or two participants do not
    /// fit together.
    pub fn build(&self) -> Result<Workflow> {
        participant::check(&self.participants)?;
        self.approvals.check(&self.participants)?;
        let count = self.participants.len();
        let executors = self.participants.iter().enumerate();
        let executors = executors
            .map(|(index, one)| self.executor(one, index + 1 == count))
            .collect::<Result<Vec<_>>>()?;
        let take = |messages: Vec<Message>, ctx: Context<Vec<Message>>| async move {
            ctx.send(messages);
            Ok(())
        };
        let input = Executor::builder("input-conversation").kind("InputToConversation");
        let input = on_input(input, take).build()?;
        let builder = self.settings.start(
            (
                features::ORCHESTRATION_SEQUENTIAL,
                "Sequential",
                HistoryKeeper::Anew,
            ),
            &input,
            &executors,
            Usual::Last,
            &[],
        )?;
        builder
            .chain([&input].into_iter().chain(&executors))
            .build()
    }
}

impl std::fmt::Debug for SequentialBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SequentialBuilder")
            .field("participants", &self.participants)
            .finish_non_exhaustive()
    }
}
