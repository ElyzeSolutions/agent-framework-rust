//! Which agent a server hosts, with all of its protocols.

use std::sync::Arc;

use agent_framework_core::types::Result;

use super::FoundryServer;
use crate::agent::refuse_workflow;
use crate::config::wrong;
use crate::{AgentSource, WorkflowSource};

/// The protocols of a server, and the id of the agent that the first one named.
#[derive(Debug, Default)]
pub(super) struct Served {
    protocols: Vec<&'static str>,
    id: Option<Arc<str>>,
}

impl Served {
    fn add(&mut self, protocol: &'static str, id: Option<&str>) -> Result<()> {
        if self.protocols.contains(&protocol) {
            return Err(wrong(format!(
                "The server has the protocol {protocol} already."
            )));
        }
        // An empty id names nobody.
        let id = id.filter(|id| !id.is_empty());
        match self.protocols.first() {
            None => self.id = id.map(Into::into),
            Some(_) if id.is_some() && id == self.id.as_deref() => {}
            Some(first) => {
                return Err(wrong(format!(
                    "A server in Microsoft Foundry hosts exactly one agent, because the service gives each hosted agent an address of \
                     its own. {first} and {protocol} do not name the same one. Give both an agent with the same id. When a function \
                     makes the agent or the workflow, give the source this id with `with_id`."
                )));
            }
        }
        self.protocols.push(protocol);
        Ok(())
    }
}

impl FoundryServer {
    /// Says that a protocol serves this agent. A [`Protocol`](super::Protocol) calls it before it adds its routes.
    ///
    /// All protocols of a server serve one agent, because the service gives each hosted agent an address of its own. Two sources have
    /// the same agent when their ids are the same.
    ///
    /// # Errors
    ///
    /// - Another protocol serves another agent, or one of the two has no id.
    /// - The server has this protocol already.
    /// - The agent is a workflow, also inside of another agent.
    pub fn serve_agent<R: Send + Sync + 'static>(
        mut self,
        protocol: &'static str,
        agent: &AgentSource<R>,
    ) -> Result<Self> {
        if let Some(agent) = agent.shared() {
            refuse_workflow(agent.as_ref())?;
        }
        self.served.add(protocol, agent.id())?;
        Ok(self)
    }

    /// The same as [`serve_agent`](Self::serve_agent), for a workflow.
    ///
    /// # Errors
    ///
    /// - Another protocol serves another workflow, or one of the two has no id.
    /// - The server has this protocol already.
    pub fn serve_workflow<R: Send + Sync + 'static>(
        mut self,
        protocol: &'static str,
        workflow: &WorkflowSource<R>,
    ) -> Result<Self> {
        self.served.add(protocol, workflow.id())?;
        Ok(self)
    }
}
