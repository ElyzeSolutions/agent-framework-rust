//! A person looks at each answer of an agent before it counts.

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::{AgentResponse, Message, Result};
use agent_framework_workflows::{
    AgentExecutor, AgentExecutorRequest, AgentExecutorResponse, Context, DataType, Executor,
    SubWorkflow, WorkflowBuilder, WorkflowData,
};
use serde::{Deserialize, Serialize};

use crate::conversation::from_person;
use crate::{Participant, ParticipantName, invalid};

/// The answer of a person to the answer of an agent. The question is the [`AgentExecutorResponse`] of the agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct AgentRequestInfoResponse {
    /// More messages for the agent, which then answers again. Without any, the answer is good. They are messages of a user, whatever
    /// their role says.
    pub messages: Vec<Message>,
}

impl AgentRequestInfoResponse {
    /// The messages of the person.
    #[must_use]
    pub fn new(messages: Vec<Message>) -> Self {
        Self { messages }
    }

    /// The answer of the agent is good.
    #[must_use]
    pub const fn approve() -> Self {
        Self {
            messages: Vec::new(),
        }
    }

    /// The agent must answer again with these messages. A text is a message of a person.
    pub fn from_messages<M: Into<Message>>(messages: impl IntoIterator<Item = M>) -> Self {
        Self {
            messages: messages.into_iter().map(Into::into).collect(),
        }
    }
}

impl WorkflowData for AgentRequestInfoResponse {
    fn data_type() -> DataType {
        DataType::named("agent_request_info_response")
    }
}

/// Makes the executor that asks a person about the answer of an agent. A good answer is its output, and new messages go back to the
/// agent.
///
/// # Errors
///
/// The id is empty.
pub fn request_info_executor(id: impl Into<Arc<str>>) -> Result<Executor> {
    ask_person(id, |answer, ctx: Context<_, AgentExecutorResponse>| {
        ctx.output(answer);
    })
}

/// The same for the last agent of an orchestration. The output of an orchestration is an [`AgentResponse`].
fn last_request_info_executor(id: impl Into<Arc<str>>) -> Result<Executor> {
    ask_person(id, |answer, ctx: Context<_, AgentResponse>| {
        ctx.output(answer.agent_response);
    })
}

fn ask_person<Y: WorkflowData>(
    id: impl Into<Arc<str>>,
    approve: fn(AgentExecutorResponse, Context<AgentExecutorRequest, Y>),
) -> Result<Executor> {
    Executor::builder(id)
        .kind("AgentRequestInfoExecutor")
        .on(|answer: AgentExecutorResponse, ctx: Context| async move {
            ctx.ask::<_, AgentRequestInfoResponse>(answer);
            Ok(())
        })
        .on_answer(
            move |answer: AgentExecutorResponse,
                  person: AgentRequestInfoResponse,
                  ctx: Context<AgentExecutorRequest, Y>| async move {
                if person.messages.is_empty() {
                    approve(answer, ctx);
                } else {
                    ctx.send(AgentExecutorRequest::new(from_person(person.messages)));
                }
                Ok(())
            },
        )
        .build()
}

/// Makes an executor out of an agent whose answers a person must approve.
///
/// It is a small workflow of its own: the agent, and an executor that asks. The request of the outer workflow has the
/// [`AgentExecutorResponse`] of the agent, and its answer is an [`AgentRequestInfoResponse`]. Nobody else sees an answer that has no
/// approval.
///
/// The builders do it for their agents with `with_request_info`.
#[derive(Clone)]
#[must_use = "`build` makes the executor"]
pub struct AgentApproval {
    agent: Arc<dyn Agent>,
    executor: AgentExecutor,
    direct_output: bool,
}

impl AgentApproval {
    /// Starts with the agent.
    pub fn new(agent: Arc<dyn Agent>) -> Self {
        Self {
            executor: AgentExecutor::new(Arc::clone(&agent)),
            agent,
            direct_output: false,
        }
    }

    /// The agent gets only the answer of the agent before it, see [`AgentExecutor::last_answer_only`].
    pub fn last_answer_only(mut self) -> Self {
        self.executor = self.executor.last_answer_only();
        self
    }

    /// Adds a user turn when the messages end with an answer, see [`AgentExecutor::user_turn_last`].
    pub fn user_turn_last(mut self) -> Self {
        self.executor = self.executor.user_turn_last();
        self
    }

    /// The good answer is an output of the outer workflow as [`AgentResponse`], and no message to the next executor. Use it for the
    /// last agent.
    pub const fn direct_output(mut self) -> Self {
        self.direct_output = true;
        self
    }

    /// Makes the executor. It has the id that an executor for the agent has.
    ///
    /// # Errors
    ///
    /// The agent has no name and no id.
    pub fn build(self) -> Result<Executor> {
        let id = AgentExecutor::id_of(&*self.agent);
        let agent = self.executor.build()?;
        let person = "agent_request_info_executor";
        let person = if self.direct_output {
            last_request_info_executor(person)?
        } else {
            request_info_executor(person)?
        };
        let inner = WorkflowBuilder::new(&agent)
            .output_from([&person])
            .edge(&agent, &person)
            .edge(&person, &agent)
            .build()?;
        let outer = SubWorkflow::new(id, &inner).propagate_requests();
        if self.direct_output {
            outer.direct_output().build()
        } else {
            outer.build()
        }
    }
}

impl std::fmt::Debug for AgentApproval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentApproval")
            .field("agent", self.agent.info())
            .field("direct_output", &self.direct_output)
            .finish_non_exhaustive()
    }
}

/// Which agents need the approval of a person.
#[derive(Debug, Clone, Default)]
pub(crate) enum Approvals {
    #[default]
    None,
    All,
    These(BTreeSet<ParticipantName>),
}

impl Approvals {
    /// These agents. An empty list means all.
    pub(crate) fn of<N: Into<ParticipantName>>(agents: impl IntoIterator<Item = N>) -> Self {
        let agents: BTreeSet<_> = agents.into_iter().map(Into::into).collect();
        if agents.is_empty() {
            Self::All
        } else {
            Self::These(agents)
        }
    }

    pub(crate) fn has(&self, agent: &Arc<dyn Agent>) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::These(agents) => agents.contains(&agent.into()),
        }
    }

    /// Finds a name that no agent has.
    pub(crate) fn check(&self, participants: &[Participant]) -> Result<()> {
        let Self::These(wanted) = self else {
            return Ok(());
        };
        let agents: Vec<ParticipantName> = participants
            .iter()
            .filter(|one| matches!(one, Participant::Agent(_)))
            .map(Into::into)
            .collect();
        let unknown = wanted.iter().filter(|name| !agents.contains(name));
        let unknown: Vec<String> = unknown.map(|name| format!("'{name}'")).collect();
        if unknown.is_empty() {
            return Ok(());
        }
        let agents: Vec<&str> = agents.iter().map(ParticipantName::as_str).collect();
        Err(invalid(format!(
            "with_request_info() names agents that are not agent participants: {}. Agent participants: {}.",
            unknown.join(", "),
            agents.join(", ")
        )))
    }
}

/// Writes the methods to ask a person about the answers of agents.
macro_rules! approval_settings {
    ($builder:ident) => {
        impl $builder {
            /// Asks a person after each answer of each agent. The person approves the answer, or gives more messages, and then the agent
            /// answers again. See [`AgentRequestInfoResponse`](crate::AgentRequestInfoResponse).
            ///
            /// An executor of your own can ask itself.
            pub fn with_request_info(mut self) -> Self {
                self.approvals = $crate::approval::Approvals::All;
                self
            }

            /// Asks a person after each answer of these agents. An empty list means all agents.
            pub fn with_request_info_for<N: Into<$crate::ParticipantName>>(
                mut self,
                agents: impl IntoIterator<Item = N>,
            ) -> Self {
                self.approvals = $crate::approval::Approvals::of(agents);
                self
            }
        }
    };
}
pub(crate) use approval_settings;
