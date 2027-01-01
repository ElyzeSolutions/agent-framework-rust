//! The names of a workflow on a worker, looked at before the first one is added.

use std::collections::{BTreeMap, BTreeSet};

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
    /// The author says that the worker can have it from another workflow.
    pub(super) is_shared: bool,
}

impl Part {
    /// True when the worker has this workflow. An equal graph is no proof, because the executors can have other code.
    fn is_of(&self, known: &Workflow) -> bool {
        let is_equal = || known.signature_hash() == self.workflow.signature_hash();
        known.is_same(&self.workflow)
            || (self.is_shared && known.name() == self.workflow.name() && is_equal())
    }
}

/// The names that have an owner. The scheduler does not look at their case.
pub(super) struct Taken {
    entities: BTreeSet<String>,
    /// The steps, with the workflow of a step that comes now.
    activities: BTreeMap<(String, String), Option<Workflow>>,
    orchestrations: BTreeSet<(String, String)>,
}

impl Taken {
    pub(super) fn new(tasks: &Tasks) -> Self {
        let names = tasks.names();
        let of = |tasks: Vec<TaskName>| {
            let tasks = tasks.into_iter();
            tasks.map(|task| (task.name.to_lowercase(), task.version))
        };
        Self {
            entities: (names.entities.iter())
                .map(|name| name.to_lowercase())
                .collect(),
            activities: of(names.activities).map(|task| (task, None)).collect(),
            orchestrations: of(names.orchestrations).collect(),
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
        if let Some(known) = tasks.workflow(&part.orchestration, &part.version) {
            if part.is_of(known) {
                return Ok(None);
            }
            return Err(invalid(format!(
                "The worker has another workflow with the name '{}' ('{}'). The scheduler finds a workflow by its name, so give one of them another name. When both come from the same code, say so with `DurableWorkflow::sharing`.",
                part.workflow.name(),
                part.orchestration
            )));
        }
        // The name of a step has no generation, so both generations of a workflow use the same ones.
        let mut steps = std::mem::take(&mut part.steps);
        steps.retain(|(name, _)| {
            let new = || self.activities.get(&key_of(name, &part.version))?.as_ref();
            let known = tasks.owner_of_step(name, &part.version).or_else(new);
            !known.is_some_and(|known| part.is_of(known))
        });
        part.steps = steps;
        for (name, _) in &part.steps {
            let (key, owner) = (key_of(name, &part.version), part.workflow.clone());
            if self.activities.insert(key, Some(owner)).is_some() {
                return Err(taken("step", name, &part));
            }
        }
        let key = key_of(&part.orchestration, &part.version);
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

fn key_of(name: &str, version: &str) -> (String, String) {
    (name.to_lowercase(), version.to_owned())
}

fn taken(kind: &str, name: &str, part: &Part) -> agent_framework_core::types::Error {
    invalid(format!(
        "The workflow '{}' needs the name '{name}' for its {kind}, and the worker has it already. Change the name of the workflow or the id of the executor.",
        part.workflow.name()
    ))
}
