//! What can be a node of a graph.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::Result;

use crate::agent::executor_id;
use crate::{AgentExecutor, Executor};

/// Something that can be a node of a graph. An [`Executor`] and an [`Agent`] become one by themselves.
///
/// An agent becomes an executor as [`AgentExecutor`] makes it without any setting. The same agent is the same node each time.
#[derive(Clone)]
pub struct Node(Part);

#[derive(Clone)]
enum Part {
    Executor(Executor),
    Agent(Arc<dyn Agent>),
}

impl fmt::Debug for Node {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            Part::Executor(executor) => executor.fmt(f),
            Part::Agent(agent) => write!(f, "Agent({})", executor_id(&**agent)),
        }
    }
}

impl From<Executor> for Node {
    fn from(executor: Executor) -> Self {
        Self(Part::Executor(executor))
    }
}

impl From<&Executor> for Node {
    fn from(executor: &Executor) -> Self {
        Self(Part::Executor(executor.clone()))
    }
}

impl From<&Arc<dyn Agent>> for Node {
    fn from(agent: &Arc<dyn Agent>) -> Self {
        Self(Part::Agent(Arc::clone(agent)))
    }
}

impl<A: Agent + 'static> From<&Arc<A>> for Node {
    fn from(agent: &Arc<A>) -> Self {
        let agent: Arc<dyn Agent> = Arc::<A>::clone(agent);
        Self(Part::Agent(agent))
    }
}

impl Node {
    /// The executor. An agent that has one in the list already gives this one.
    pub(super) fn executor(self, known: &[Executor]) -> Result<Executor> {
        match self.0 {
            Part::Executor(executor) => Ok(executor),
            Part::Agent(agent) => match find(known, &agent) {
                Some(known) => Ok(known.clone()),
                None => AgentExecutor::new(agent).build(),
            },
        }
    }

    /// The id of the executor.
    pub(super) fn id(&self, known: &[Executor]) -> String {
        match &self.0 {
            Part::Executor(executor) => executor.id().to_owned(),
            Part::Agent(agent) => match find(known, agent) {
                Some(known) => known.id().to_owned(),
                None => executor_id(&**agent).as_ref().to_owned(),
            },
        }
    }
}

fn find<'a>(known: &'a [Executor], agent: &Arc<dyn Agent>) -> Option<&'a Executor> {
    let is_same =
        |other: &Arc<dyn Agent>| std::ptr::addr_eq(&raw const **other, &raw const **agent);
    let mut known = known.iter();
    known.find(|one| one.agent().is_some_and(is_same))
}
