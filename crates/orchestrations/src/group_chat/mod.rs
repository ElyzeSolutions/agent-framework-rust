//! A conversation that an orchestrator leads.

mod agent;
mod manager;
mod orchestrator;
mod output;

use std::sync::Arc;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::{Error, Result};
use agent_framework_core::{Agent, share};
use agent_framework_workflows::{AgentExecutor, BoxError, Executor, HistoryKeeper, Workflow};

pub use agent::AgentManager;
pub use manager::{GroupChatDecision, GroupChatManager, GroupChatState, RoundRobinManager};
pub use output::AgentOrchestrationOutput;

use crate::approval::{AgentApproval, Approvals, approval_settings};
use crate::conversation::{Termination, termination_settings};
use crate::invalid;
use crate::leader::{Leader, MakeManager};
use crate::participant::Participant;
use crate::settings::{Settings, Usual, shared_settings};
use crate::team::{Team, check_names, connect};
use manager::Selection;
use orchestrator::Orchestrator;

const DEFAULT_ID: &str = "group_chat_orchestrator";
const DEFAULT_ROUNDS: usize = 40;

/// Builds a workflow in which the participants talk with each other, one at a time. An orchestrator says who speaks next.
///
/// All participants get each input and each answer, but only the texts: calls of tools and thoughts stay with the agent that made them.
/// The one that has the turn answers. The output of the workflow is the last message of the orchestrator, for example the final message of
/// an [`AgentManager`]. See the answers of the participants with [`GroupChatBuilder::intermediate_from_all`].
///
/// Choose one way to find the next speaker: [`GroupChatBuilder::select`], [`GroupChatBuilder::manager_agent`] or
/// [`GroupChatBuilder::manager`]. The chat ends when the manager says so, when the termination condition is met, or after 40 rounds.
///
/// An executor of your own takes a [`GroupChatParticipantMessage`](crate::GroupChatParticipantMessage) and a
/// [`GroupChatRequestMessage`](crate::GroupChatRequestMessage), and answers with a
/// [`GroupChatResponseMessage`](crate::GroupChatResponseMessage).
///
/// ```
/// # use std::sync::Arc;
/// # use agent_framework_core::{Agent, types::Result};
/// # use agent_framework_orchestrations::GroupChatBuilder;
/// # use agent_framework_workflows::Workflow;
/// # fn example(writer: Arc<dyn Agent>, critic: Arc<dyn Agent>) -> Result<Workflow> {
/// GroupChatBuilder::new([&writer, &critic])
///     .select(|chat| async move {
///         let names = ["writer", "critic"];
///         Ok(names[chat.current_round % 2].to_owned())
///     })
///     .termination_condition(|messages| messages.iter().any(|one| one.text().contains("approved")))
///     .max_rounds(10)
///     .build()
/// # }
/// ```
#[derive(Clone)]
#[must_use = "`build` makes the workflow"]
pub struct GroupChatBuilder {
    participants: Vec<Participant>,
    settings: Settings,
    approvals: Approvals,
    termination: Termination,
    manager: Option<MakeManager<dyn GroupChatManager>>,
    id: Option<Arc<str>>,
    orchestrator_name: Option<String>,
    max_rounds: Option<usize>,
    error: Option<Error>,
}

shared_settings!(GroupChatBuilder);
approval_settings!(GroupChatBuilder);
termination_settings!(GroupChatBuilder);

impl GroupChatBuilder {
    /// Starts with the participants. Each agent needs a name.
    pub fn new<P: Into<Participant>>(participants: impl IntoIterator<Item = P>) -> Self {
        Self {
            participants: participants.into_iter().map(Into::into).collect(),
            settings: Settings::default(),
            approvals: Approvals::None,
            termination: Termination::default(),
            manager: None,
            id: None,
            orchestrator_name: None,
            max_rounds: Some(DEFAULT_ROUNDS),
            error: None,
        }
    }

    /// Asks this function for the name of the next speaker.
    pub fn select<F, R>(self, choose: F) -> Self
    where
        F: Fn(GroupChatState) -> R + Send + Sync + 'static,
        R: Future<Output = Result<String, BoxError>> + Send + 'static,
    {
        let selection = Selection::new(choose);
        self.manager(move || selection.clone())
    }

    /// Lets this agent choose the next speaker and the end. Each workflow gets an [`AgentManager`] with a new session.
    ///
    /// Use [`GroupChatBuilder::manager`] to change something of the [`AgentManager`].
    pub fn manager_agent(self, agent: impl Agent + 'static) -> Self {
        let agent: Arc<dyn Agent> = share(agent, |it| it);
        self.manager(move || AgentManager::new(Arc::clone(&agent)))
    }

    /// Lets a manager of your own lead the chat. Each [`GroupChatBuilder::build`] calls the function one time. So does an agent of the
    /// workflow when another session begins.
    pub fn manager<M: GroupChatManager + 'static>(
        mut self,
        make: impl Fn() -> M + Send + Sync + 'static,
    ) -> Self {
        if self.manager.is_some() {
            let text = "Exactly one of select, manager_agent or manager must be provided.";
            self.error.get_or_insert_with(|| invalid(text));
        }
        self.manager = Some(Arc::new(move || Arc::new(make())));
        self
    }

    /// The id of the orchestrator in the workflow. Without one, it is the id of the manager, or `group_chat_orchestrator`.
    pub fn orchestrator_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The name of the orchestrator as the author of its messages. Without one, it is the id of the orchestrator.
    pub fn orchestrator_name(mut self, name: impl Into<String>) -> Self {
        self.orchestrator_name = Some(name.into());
        self
    }

    /// Ends the chat after so many rounds for one input. One round is one answer of a participant. The default is 40, and the smallest
    /// limit is 1. With `None`, only the manager or the termination condition ends the chat.
    pub fn max_rounds(mut self, rounds: impl Into<Option<usize>>) -> Self {
        self.max_rounds = rounds.into().map(|rounds| rounds.max(1));
        self
    }

    fn executor(&self, participant: &Participant) -> Result<Executor> {
        match participant {
            Participant::Executor(executor) => Ok(executor.clone()),
            Participant::Agent(agent) if self.approvals.has(agent) => {
                AgentApproval::new(Arc::clone(agent)).build()
            }
            Participant::Agent(agent) => AgentExecutor::new(Arc::clone(agent)).build(),
        }
    }

    /// Makes the workflow. Each call makes a new one, and its agents start with new sessions.
    ///
    /// # Errors
    ///
    /// There are no participants, an agent has no name, two have the same name, there is not exactly one manager, or a setting names a
    /// participant that is not there.
    pub fn build(&self) -> Result<Workflow> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        check_names(&self.participants)?;
        let Some(make) = &self.manager else {
            return Err(invalid(
                "No orchestrator has been configured. Call select, manager_agent or manager.",
            ));
        };
        self.approvals.check(&self.participants)?;
        let executors = self.participants.iter().map(|one| self.executor(one));
        let executors = executors.collect::<Result<Vec<_>>>()?;
        let manager = Leader::new(make);
        let id = self.id.clone().or_else(|| manager.get().id());
        let id = id.unwrap_or_else(|| DEFAULT_ID.into());
        let name = self.orchestrator_name.as_deref();
        let name = name.filter(|name| !name.is_empty()).unwrap_or(&id);
        let team = Team::new(&self.participants, &executors);
        let mut orchestrator = Orchestrator::new(name.to_owned(), team, manager);
        orchestrator.max_rounds = self.max_rounds;
        orchestrator.termination = self.termination.clone();
        let orchestrator = orchestrator.executor(id)?;
        let mut settings = self.settings.clone();
        // One round of the chat is two rounds of the workflow. The limit of the chat must come first.
        let rounds = self.max_rounds.map_or(usize::MAX, |rounds| {
            rounds.saturating_mul(2).saturating_add(10).max(100)
        });
        settings.max_iterations.get_or_insert(rounds);
        let extra = std::slice::from_ref(&orchestrator);
        let builder = settings.start(
            (
                features::ORCHESTRATION_GROUP_CHAT,
                "GroupChat",
                HistoryKeeper::Kept,
            ),
            &orchestrator,
            &executors,
            Usual::None,
            extra,
        )?;
        connect(builder, &orchestrator, &executors).build()
    }
}

impl std::fmt::Debug for GroupChatBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupChatBuilder")
            .field("participants", &self.participants)
            .field("max_rounds", &self.max_rounds)
            .finish_non_exhaustive()
    }
}
