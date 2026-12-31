//! The names of a workflow on a worker, looked at before the first one is added.

use std::collections::BTreeSet;

use agent_framework_core::types::Result;
use agent_framework_workflows::Workflow;

use super::step::ExecutorStep;
use crate::entity::DurableAgent;
use crate::invalid;
use crate::worker::{TaskName, Tasks};

/// What a worker needs for one workflow, without the ones inside of it.
pub(super) struct Part {
    pub(super) workflow: Workflow,
    pub(super) orchestration: String,
    pub(super) version: String,
    pub(super) steps: Vec<(String, ExecutorStep)>,
    pub(super) agents: Vec<DurableAgent>,
}

/// The names that have an owner. The scheduler does not look at their case.
pub(super) struct Taken {
    entities: BTreeSet<String>,
    activities: BTreeSet<(String, String)>,
    orchestrations: BTreeSet<(String, String)>,
}

impl Taken {
    pub(super) fn new(tasks: &Tasks) -> Self {
        let names = tasks.names();
        let of = |tasks: Vec<TaskName>| {
            let tasks = tasks.into_iter();
            let tasks = tasks.map(|task| (task.name.to_lowercase(), task.version));
            tasks.collect()
        };
        Self {
            entities: (names.entities.iter())
                .map(|name| name.to_lowercase())
                .collect(),
            activities: of(names.activities),
            orchestrations: of(names.orchestrations),
        }
    }

    /// Takes the names of a workflow, and gives back what is new. None: the worker has the same workflow already.
    pub(super) fn take(&mut self, mut part: Part, tasks: &Tasks) -> Result<Option<Part>> {
        let mut new = Vec::new();
        for agent in std::mem::take(&mut part.agents) {
            if self.is_new(&agent, &part, tasks)? {
                new.push(agent);
            }
        }
        part.agents = new;
        let signature = part.workflow.signature_hash();
        if tasks.has_same(&part.orchestration, &part.version, signature)? {
            return Ok(None);
        }
        // The name of a step has no generation, so both generations of a workflow use the same ones.
        let is_new = |name: &str| !tasks.has_step(name, &part.version, signature);
        part.steps.retain(|(name, _)| is_new(name));
        for (name, _) in &part.steps {
            let key = (name.to_lowercase(), part.version.clone());
            if !self.activities.insert(key) {
                return Err(taken("step", name, &part));
            }
        }
        let key = (part.orchestration.to_lowercase(), part.version.clone());
        if !self.orchestrations.insert(key) {
            return Err(taken("orchestration", &part.orchestration, &part));
        }
        Ok(Some(part))
    }

    /// False: this workflow has the agent on the worker already.
    fn is_new(&mut self, agent: &DurableAgent, part: &Part, tasks: &Tasks) -> Result<bool> {
        let entities = agent.entities()?;
        let known = entities
            .iter()
            .filter_map(|entity| tasks.agent_of(entity, &part.orchestration));
        let known: Vec<_> = known.collect();
        if known.len() == entities.len() {
            if known.iter().all(|known| known.is_like(agent)) {
                return Ok(false);
            }
            return Err(invalid(format!(
                "The agent '{}' of the workflow '{}' is on the worker with other settings.",
                agent.name(),
                part.workflow.name()
            )));
        }
        for entity in entities {
            if !self.entities.insert(entity.to_lowercase()) {
                return Err(taken("agent", &entity, part));
            }
        }
        Ok(true)
    }
}

fn taken(kind: &str, name: &str, part: &Part) -> agent_framework_core::types::Error {
    invalid(format!(
        "The workflow '{}' needs the name '{name}' for its {kind}, and the worker has it already. Change the name of the workflow or the id of the executor.",
        part.workflow.name()
    ))
}
