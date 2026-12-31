//! Orchestrations that read their history themselves.
//!
//! The code of a workflow waits for the first of steps, entities, inner workflows and events. The SDK has no such wait, so the
//! workflow gets the whole item of the scheduler.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_workflows::Workflow;
use durabletask::wire::history_event::EventType;
use durabletask::wire::{OrchestratorRequest, OrchestratorResponse};

use crate::entity::DurableAgent;

/// Runs one turn. An error gives the item back.
pub(crate) type Replayed =
    Arc<dyn Fn(OrchestratorRequest) -> anyhow::Result<OrchestratorResponse> + Send + Sync>;

/// What the worker knows about workflows. All names have small letters.
#[derive(Default)]
pub(super) struct Replays {
    /// The workflow and its code by name and version.
    code: HashMap<(String, String), (Workflow, Replayed)>,
    /// The agents of workflows by the name of their entity, with the orchestration of the workflow.
    agents: HashMap<String, (String, DurableAgent)>,
    /// The workflow by the name and the version of a step.
    steps: HashMap<(String, String), Workflow>,
}

impl Replays {
    pub(super) fn add(&mut self, name: &str, version: &str, workflow: Workflow, code: Replayed) {
        let key = (name.to_lowercase(), version.to_owned());
        self.code.insert(key, (workflow, code));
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

    /// The workflow with the name of this orchestration.
    pub(super) fn workflow(&self, name: &str, version: &str) -> Option<&Workflow> {
        let known = self.code.get(&(name.to_lowercase(), version.to_owned()));
        known.map(|(workflow, _)| workflow)
    }

    pub(super) fn own_step(&mut self, name: &str, version: &str, workflow: &Workflow) {
        let key = (name.to_lowercase(), version.to_owned());
        self.steps.insert(key, workflow.clone());
    }

    /// The workflow that has the step. Both generations of names share it.
    pub(super) fn owner_of_step(&self, name: &str, version: &str) -> Option<&Workflow> {
        self.steps.get(&(name.to_lowercase(), version.to_owned()))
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
