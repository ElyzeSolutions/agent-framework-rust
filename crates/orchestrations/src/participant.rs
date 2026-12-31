//! Who takes part in an orchestration.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::Agent;
use agent_framework_core::types::Result;
use agent_framework_workflows::{AgentExecutor, Executor};

use crate::invalid;

/// An agent, an `Arc` of an agent, or an executor of your own. Each one becomes a participant by itself.
#[derive(Clone)]
pub enum Participant {
    /// An agent. The orchestration makes an executor out of it. Its id is the name of the agent, or the id of an agent without a name.
    Agent(Arc<dyn Agent>),
    /// An executor.
    Executor(Executor),
}

impl Participant {
    /// The id of its executor.
    #[must_use]
    pub fn id(&self) -> Arc<str> {
        match self {
            Self::Agent(agent) => AgentExecutor::id_of(&**agent),
            Self::Executor(executor) => executor.id().into(),
        }
    }
}

impl fmt::Debug for Participant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Agent(agent) => f.debug_tuple("Agent").field(agent.info()).finish(),
            Self::Executor(executor) => executor.fmt(f),
        }
    }
}

impl From<&Self> for Participant {
    fn from(participant: &Self) -> Self {
        participant.clone()
    }
}

impl From<Arc<dyn Agent>> for Participant {
    fn from(agent: Arc<dyn Agent>) -> Self {
        Self::Agent(agent)
    }
}

impl From<&Arc<dyn Agent>> for Participant {
    fn from(agent: &Arc<dyn Agent>) -> Self {
        Self::Agent(Arc::clone(agent))
    }
}

impl<A: Agent + 'static> From<Arc<A>> for Participant {
    fn from(agent: Arc<A>) -> Self {
        Self::Agent(agent)
    }
}

impl<A: Agent + 'static> From<&Arc<A>> for Participant {
    fn from(agent: &Arc<A>) -> Self {
        Self::from(Arc::clone(agent))
    }
}

impl From<ChatAgent> for Participant {
    fn from(agent: ChatAgent) -> Self {
        Self::Agent(Arc::new(agent))
    }
}

/// Each call makes another participant. To use one agent in two places, give an `Arc` of it.
impl From<&ChatAgent> for Participant {
    fn from(agent: &ChatAgent) -> Self {
        Self::from(agent.clone())
    }
}

impl From<Executor> for Participant {
    fn from(executor: Executor) -> Self {
        Self::Executor(executor)
    }
}

impl From<&Executor> for Participant {
    fn from(executor: &Executor) -> Self {
        Self::Executor(executor.clone())
    }
}

/// Names a participant in a setting: its id, the agent or the executor.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParticipantName(Arc<str>);

impl ParticipantName {
    /// The id of the executor.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ParticipantName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ParticipantName {
    fn from(name: &str) -> Self {
        Self(name.into())
    }
}

impl From<String> for ParticipantName {
    fn from(name: String) -> Self {
        Self(name.into())
    }
}

impl From<&Participant> for ParticipantName {
    fn from(participant: &Participant) -> Self {
        Self(participant.id())
    }
}

impl From<&Arc<dyn Agent>> for ParticipantName {
    fn from(agent: &Arc<dyn Agent>) -> Self {
        Self(AgentExecutor::id_of(&**agent))
    }
}

impl<A: Agent + 'static> From<&Arc<A>> for ParticipantName {
    fn from(agent: &Arc<A>) -> Self {
        Self(AgentExecutor::id_of(&**agent))
    }
}

impl From<&ChatAgent> for ParticipantName {
    fn from(agent: &ChatAgent) -> Self {
        Self(AgentExecutor::id_of(agent))
    }
}

impl From<&Executor> for ParticipantName {
    fn from(executor: &Executor) -> Self {
        Self(executor.id().into())
    }
}

/// Finds a list without participants, and one that has the same participant two times.
pub(crate) fn check(participants: &[Participant]) -> Result<()> {
    if participants.is_empty() {
        return Err(invalid("participants cannot be empty"));
    }
    let mut agents = BTreeSet::new();
    let mut executors = BTreeSet::new();
    for participant in participants {
        match participant {
            Participant::Agent(agent) => {
                if !agents.insert(Arc::as_ptr(agent).cast::<()>()) {
                    let text =
                        "Duplicate agent participant detected (same agent instance provided twice)";
                    return Err(invalid(text));
                }
            }
            Participant::Executor(executor) => {
                if !executors.insert(executor.id()) {
                    let id = executor.id();
                    let text = format!("Duplicate executor participant detected: id '{id}'");
                    return Err(invalid(text));
                }
            }
        }
    }
    Ok(())
}
