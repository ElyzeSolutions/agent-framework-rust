//! Orchestrations that read their history themselves.
//!
//! The code of a workflow waits for the first of steps, entities, inner workflows and events. The SDK has no such wait, so the
//! workflow gets the whole item of the scheduler.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use durabletask::wire::history_event::EventType;
use durabletask::wire::{OrchestratorRequest, OrchestratorResponse};

use crate::entity::DurableAgent;

/// Runs one turn. An error gives the item back.
pub(crate) type Replayed =
    Arc<dyn Fn(OrchestratorRequest) -> anyhow::Result<OrchestratorResponse> + Send + Sync>;

/// What the worker knows about workflows. All names have small letters.
#[derive(Default)]
pub(super) struct Replays {
    /// The form and the code by name and version.
    code: HashMap<(String, String), (String, Replayed)>,
    /// The agents of workflows by the name of their entity, with the orchestration of the workflow.
    agents: HashMap<String, (String, DurableAgent)>,
    /// The form of the workflow by the name and the version of a step.
    steps: HashMap<(String, String), String>,
}

impl Replays {
    pub(super) fn add(&mut self, name: &str, version: &str, signature: String, code: Replayed) {
        let key = (name.to_lowercase(), version.to_owned());
        self.code.insert(key, (signature, code));
    }

    pub(super) fn own(&mut self, entity: &str, orchestration: &str, agent: DurableAgent) {
        let owner = (orchestration.to_lowercase(), agent);
        self.agents.insert(entity.to_lowercase(), owner);
    }

    /// The agent of this workflow with this entity, if the worker has it.
    pub(super) fn agent_of(&self, entity: &str, orchestration: &str) -> Option<&DurableAgent> {
        let (owner, agent) = self.agents.get(&entity.to_lowercase())?;
        (*owner == orchestration.to_lowercase()).then_some(agent)
    }

    /// True when the same workflow is there already. Another one with the name is an error.
    pub(super) fn has_same(&self, name: &str, version: &str, signature: &str) -> Result<bool> {
        match self.code.get(&(name.to_lowercase(), version.to_owned())) {
            None => Ok(false),
            Some((known, _)) if known == signature => Ok(true),
            Some(_) => Err(Error::new(
                ErrorKind::InvalidValue,
                format!("The worker has another workflow with the name '{name}'."),
            )),
        }
    }

    pub(super) fn own_step(&mut self, name: &str, version: &str, signature: &str) {
        let key = (name.to_lowercase(), version.to_owned());
        self.steps.insert(key, signature.to_owned());
    }

    /// True when a workflow of this form has the step. It can be there for the other generation of names.
    pub(super) fn has_step(&self, name: &str, version: &str, signature: &str) -> bool {
        let known = self.steps.get(&(name.to_lowercase(), version.to_owned()));
        known.is_some_and(|known| known == signature)
    }

    pub(super) fn find(&self, request: &OrchestratorRequest) -> Option<Replayed> {
        if self.code.is_empty() {
            return None;
        }
        let events = request.past_events.iter().chain(&request.new_events);
        let start = events.filter_map(|event| match &event.event_type {
            Some(EventType::ExecutionStarted(start)) => Some(start),
            _ => None,
        });
        let start = start.into_iter().next()?;
        let version = start.version.clone().unwrap_or_default();
        let found = self.code.get(&(start.name.to_lowercase(), version));
        found.map(|(_, code)| Arc::clone(code))
    }
}
