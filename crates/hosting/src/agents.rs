//! The agents of one server.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::AgentState;

/// Agents that a caller chooses by name.
#[derive(Debug, Clone, Default)]
pub struct Agents(BTreeMap<Arc<str>, AgentState>);

impl Agents {
    /// No agent.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an agent under its own name.
    ///
    /// # Errors
    ///
    /// The name is blank, or another agent has it.
    pub fn with(mut self, agent: AgentState) -> Result<Self> {
        let name: Arc<str> = agent.name().into();
        if name.trim().is_empty() {
            let text = "The name of an agent must not be blank.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        if self.0.contains_key(&name) {
            let text = format!("There are two agents with the name '{name}'.");
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        self.0.insert(name, agent);
        Ok(self)
    }

    /// The agent with this name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&AgentState> {
        self.0.get(name)
    }

    /// The only agent, when there is one.
    #[must_use]
    pub fn only(&self) -> Option<&AgentState> {
        let mut agents = self.0.values();
        agents.next().filter(|_| agents.next().is_none())
    }

    /// All names in their order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(|name| &**name)
    }
}
