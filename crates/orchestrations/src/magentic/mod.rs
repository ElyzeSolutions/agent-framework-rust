//! A team that a manager plans for.

mod json;
mod ledger;
mod manager;
mod orchestrator;
mod prompts;
mod standard;
mod types;

use std::sync::Arc;

use agent_framework_core::telemetry::features;
use agent_framework_core::types::{Error, Result};
use agent_framework_core::{Agent, share};
use agent_framework_workflows::{
    AgentExecutor, Context, Executor, HistoryKeeper, Memory, Workflow,
};

pub use ledger::{MagenticProgressLedger, MagenticProgressLedgerItem};
pub use manager::MagenticManager;
pub use prompts::MagenticPrompts;
pub use standard::{MagenticTaskLedger, StandardMagenticManager};
pub use types::{
    MAGENTIC_ORCHESTRATOR_EVENT, MagenticContext, MagenticOrchestratorEvent,
    MagenticPlanReviewRequest, MagenticPlanReviewResponse, MagenticResetSignal,
};

use crate::invalid;
use crate::leader::{Leader, MakeManager};
use crate::participant::Participant;
use crate::settings::{Settings, Usual, shared_settings};
use crate::team::{Team, check_names, connect};
use orchestrator::{Limits, Orchestrator, is_resettable};

/// The author of the messages that a manager writes for the team.
pub const MAGENTIC_MANAGER_NAME: &str = "magentic_manager";

const ORCHESTRATOR_ID: &str = "magentic_orchestrator";
const DEFAULT_ROUNDS: usize = 50;
const DEFAULT_STALLS: usize = 3;

/// Builds a workflow after the pattern of Magentic-One: a manager makes a plan for the task, gives instructions to one participant after
/// the other, looks at the progress after each answer, and writes the final answer.
///
/// - The input is one message with the task. One workflow does one task. As an agent, it does one task for each session.
/// - The one that has the turn sees its instruction and the answers of the others before it, but only their texts. It does not see the
///   task or the plan, so the manager puts everything into the instruction.
/// - When the team makes no progress, all participants forget what they did, and the manager makes a new plan.
/// - The output of the workflow is the final answer. See the answers of the participants with [`MagenticBuilder::intermediate_from_all`].
///   The events [`MAGENTIC_ORCHESTRATOR_EVENT`] show the plans and the thoughts about the progress.
/// - With [`MagenticBuilder::plan_review`], a person looks at each plan first: the run ends with a [`MagenticPlanReviewRequest`].
///
/// An executor of your own takes and gives the same messages as in a [`GroupChatBuilder`](crate::GroupChatBuilder). It can also take a
/// [`MagenticResetSignal`].
///
/// ```
/// # use std::sync::Arc;
/// # use agent_framework_core::{Agent, types::{AgentResponse, Result}};
/// # use agent_framework_orchestrations::MagenticBuilder;
/// # async fn example(manager: Arc<dyn Agent>, researcher: Arc<dyn Agent>, coder: Arc<dyn Agent>) -> Result<()> {
/// let workflow = MagenticBuilder::new([&researcher, &coder])
///     .manager_agent(manager)
///     .max_rounds(20)
///     .build()?;
/// let result = workflow.run("Compare the energy use of three languages.".to_owned()).await?;
/// for answer in result.outputs::<AgentResponse>() {
///     println!("{}", answer.text());
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
#[must_use = "`build` makes the workflow"]
pub struct MagenticBuilder {
    participants: Vec<Participant>,
    settings: Settings,
    manager: Option<MakeManager<dyn MagenticManager>>,
    limits: Limits,
    plan_review: bool,
    error: Option<Error>,
}

shared_settings!(MagenticBuilder);

impl MagenticBuilder {
    /// Starts with the participants. Each agent needs a name, and the manager reads its description.
    pub fn new<P: Into<Participant>>(participants: impl IntoIterator<Item = P>) -> Self {
        Self {
            participants: participants.into_iter().map(Into::into).collect(),
            settings: Settings::default(),
            manager: None,
            limits: Limits {
                rounds: Some(DEFAULT_ROUNDS),
                stalls: DEFAULT_STALLS,
                resets: None,
            },
            plan_review: false,
            error: None,
        }
    }

    /// Lets this agent plan. Each workflow gets a new [`StandardMagenticManager`].
    ///
    /// Use [`MagenticBuilder::manager`] to change something of the [`StandardMagenticManager`], for example its prompts.
    pub fn manager_agent(self, agent: impl Agent + 'static) -> Self {
        let agent: Arc<dyn Agent> = share(agent, |it| it);
        self.manager(move || StandardMagenticManager::new(Arc::clone(&agent)))
    }

    /// Lets this manager plan. Each [`MagenticBuilder::build`] calls the function one time. So does an agent of the workflow when
    /// another session begins.
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use agent_framework_core::Agent;
    /// # use agent_framework_orchestrations::{MagenticBuilder, StandardMagenticManager};
    /// # fn example(agent: Arc<dyn Agent>, coder: Arc<dyn Agent>) -> MagenticBuilder {
    /// MagenticBuilder::new([&coder]).manager(move || {
    ///     StandardMagenticManager::new(Arc::clone(&agent)).response_language("French")
    /// })
    /// # }
    /// ```
    pub fn manager<M: MagenticManager + 'static>(
        mut self,
        make: impl Fn() -> M + Send + Sync + 'static,
    ) -> Self {
        if self.manager.is_some() {
            let text = "Exactly one of manager_agent or manager must be provided.";
            self.error.get_or_insert_with(|| invalid(text));
        }
        self.manager = Some(Arc::new(move || Arc::new(make())));
        self
    }

    /// Lets a person look at the first plan and at each new one, before the team works with it. The default is false.
    pub const fn plan_review(mut self, enabled: bool) -> Self {
        self.plan_review = enabled;
        self
    }

    /// Ends the work after so many rounds. In each round, the manager looks at the progress one time. The default is 50, and the smallest
    /// limit is 1. With `None`, only the manager and the limit of resets end the work.
    pub fn max_rounds(mut self, rounds: impl Into<Option<usize>>) -> Self {
        self.limits.rounds = rounds.into().map(|rounds| rounds.max(1));
        self
    }

    /// Makes a new plan after more than so many rounds without progress. The default is 3.
    pub const fn max_stalls(mut self, stalls: usize) -> Self {
        self.limits.stalls = stalls;
        self
    }

    /// Ends the work when the team began again so many times. The default is no limit.
    pub fn max_resets(mut self, resets: impl Into<Option<usize>>) -> Self {
        self.limits.resets = resets.into();
        self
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
                "No manager configured. Call manager_agent or manager.",
            ));
        };
        let executors = self.participants.iter().map(executor);
        let executors = executors.collect::<Result<Vec<_>>>()?;
        let resettable = executors.iter().filter(|one| is_resettable(one));
        let orchestrator = Orchestrator {
            team: Team::new(&self.participants, &executors),
            resettable: resettable.map(|one| one.id().to_owned()).collect(),
            manager: Leader::new(make),
            limits: self.limits,
            plan_review: self.plan_review,
            memory: Memory::default(),
        };
        let orchestrator = orchestrator.executor(ORCHESTRATOR_ID)?;
        let mut settings = self.settings.clone();
        // One round of the team is two rounds of the workflow. The limit of the team must come first.
        let rounds = self.limits.rounds.map_or(usize::MAX, |rounds| {
            rounds.saturating_mul(2).saturating_add(10).max(100)
        });
        settings.max_iterations.get_or_insert(rounds);
        let extra = std::slice::from_ref(&orchestrator);
        let builder = settings.start(
            (
                features::ORCHESTRATION_MAGENTIC,
                "Magentic",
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

/// An agent of the team forgets everything at a [`MagenticResetSignal`].
fn executor(participant: &Participant) -> Result<Executor> {
    match participant {
        Participant::Executor(executor) => Ok(executor.clone()),
        Participant::Agent(agent) => {
            let (build, host) = AgentExecutor::new(Arc::clone(agent)).parts()?;
            build
                .on(move |_: MagenticResetSignal, _: Context| {
                    host.reset();
                    std::future::ready(Ok(()))
                })
                .build()
        }
    }
}

impl std::fmt::Debug for MagenticBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MagenticBuilder")
            .field("participants", &self.participants)
            .field("limits", &self.limits)
            .field("plan_review", &self.plan_review)
            .finish_non_exhaustive()
    }
}
