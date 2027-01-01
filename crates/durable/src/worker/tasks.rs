//! The names that a worker knows, with their code.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::Workflow;
use anyhow::bail;
use durabletask::task_registry::{Orchestration, TaskRegistry};
use durabletask::wire::{OrchestratorRequest, OrchestratorResponse};
use serde_json::Value;

use super::replayed::{Replayed, Replays};
use super::{ActivityHandler, EntityHandler};
use crate::entity::DurableAgent;
use crate::sdk_gaps::{async_handlers, names};

/// The names that a worker knows, with their code. Names are compared without case.
#[derive(Default)]
pub struct Tasks(TaskRegistry, Replays);

impl Tasks {
    /// No names.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the code of an entity.
    ///
    /// # Errors
    /// The name is empty, has an `@`, or is there already.
    pub fn entity(&mut self, name: &str, handler: impl EntityHandler + 'static) -> Result<()> {
        let added = self
            .0
            .add_entity(name, Some(async_handlers::entity(Arc::new(handler))));
        added.map_err(|_| refused("entity", name))
    }

    /// Says if the name of an entity is free.
    pub(crate) fn check_entity(&self, name: &str) -> Result<()> {
        let name = name.to_lowercase();
        let known = self.0.snapshot().entities;
        if known.iter().any(|known| known.to_lowercase() == name) {
            return Err(refused("entity", &name));
        }
        Ok(())
    }

    /// Adds the code of a step. An empty version is for calls without a version.
    ///
    /// # Errors
    /// The name is empty, or the name with this version is there already.
    pub fn activity(
        &mut self,
        name: &str,
        version: &str,
        handler: impl ActivityHandler + 'static,
    ) -> Result<()> {
        let handler = async_handlers::activity(Arc::new(handler));
        let added = self.0.add_activity(name, version, Some(handler));
        added.map_err(|_| refused("activity", name))
    }

    /// Adds the code of an orchestration, with the names of all steps that it calls.
    ///
    /// The code runs again from its start after each step. So it reads no clock, no random value, no file and no network, and it gives
    /// an error of the context back at once.
    ///
    /// # Errors
    /// The name is empty, or the name with this version is there already.
    pub fn orchestration(
        &mut self,
        name: &str,
        version: &str,
        activities: impl IntoIterator<Item = String>,
        code: impl Fn(&mut Orchestration<'_, '_>, Value) -> anyhow::Result<Value>
        + Send
        + Sync
        + 'static,
    ) -> Result<()> {
        // A second registration must not keep its names for ever. `has_orchestrator` also finds the code without a version, and that one
        // can stand beside this one.
        let known = self.0.snapshot().orchestrators;
        let is_known = (known.iter()).any(|one| one.name == name && one.version == version);
        if is_known || name.is_empty() {
            return Err(refused("orchestration", name));
        }
        let activities = names::for_ever(activities);
        let code = async_handlers::orchestration(code);
        let added = self
            .0
            .add_orchestrator(name, version, activities, Some(code));
        added.map_err(|_| refused("orchestration", name))
    }

    /// Adds an orchestration that reads its history itself.
    pub(crate) fn replayed(
        &mut self,
        name: &str,
        version: &str,
        workflow: Workflow,
        code: impl Fn(OrchestratorRequest) -> anyhow::Result<OrchestratorResponse>
        + Send
        + Sync
        + 'static,
    ) -> Result<()> {
        // The scheduler asks the registry which names this worker knows.
        self.orchestration(name, version, [], |_, _| {
            bail!("a workflow has its own code")
        })?;
        self.1.add(name, version, workflow, Arc::new(code));
        Ok(())
    }

    /// The workflow with the name of this orchestration, if the worker has one.
    pub(crate) fn workflow(&self, name: &str, version: &str) -> Option<&Workflow> {
        self.1.workflow(name, version)
    }

    /// The own code of an orchestration, if it has one.
    pub(crate) fn find_replayed(&self, request: &OrchestratorRequest) -> Option<Replayed> {
        self.1.find(request)
    }

    /// Adds an agent of a workflow.
    pub(crate) fn own_agent(&mut self, orchestration: &str, agent: &DurableAgent) -> Result<()> {
        agent.clone().register(self)?;
        for entity in agent.entities()? {
            self.1.own(&entity, orchestration, agent.clone());
        }
        Ok(())
    }

    /// Adds a step of this workflow.
    pub(crate) fn own_step(
        &mut self,
        name: &str,
        version: &str,
        workflow: &Workflow,
        handler: impl ActivityHandler + 'static,
    ) -> Result<()> {
        self.activity(name, version, handler)?;
        self.1.own_step(name, version, workflow);
        Ok(())
    }

    /// The workflow that has the step, if the worker has one.
    pub(crate) fn owner_of_step(&self, name: &str, version: &str) -> Option<&Workflow> {
        self.1.owner_of_step(name, version)
    }

    /// The agent of this workflow with this entity, if it is there.
    pub(crate) fn agent_of(&self, entity: &str, orchestration: &str) -> Option<&DurableAgent> {
        self.1.agent_of(entity, orchestration)
    }

    /// All names, for a host that must list them.
    #[must_use]
    pub fn names(&self) -> TaskNames {
        let names = self.0.snapshot();
        let of = |list: Vec<durabletask::task_registry::Registration>| {
            let list = list.into_iter().map(|one| TaskName {
                name: one.name,
                version: one.version,
            });
            list.collect()
        };
        TaskNames {
            entities: names.entities,
            activities: of(names.activities),
            orchestrations: of(names.orchestrators),
        }
    }

    pub(crate) const fn registry(&self) -> &TaskRegistry {
        &self.0
    }
}

/// The names in [`Tasks`], in alphabetical order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskNames {
    /// The entities.
    pub entities: Vec<String>,
    /// The steps.
    pub activities: Vec<TaskName>,
    /// The orchestrations.
    pub orchestrations: Vec<TaskName>,
}

/// One name with its version.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskName {
    /// The name.
    pub name: String,
    /// The version. Empty: the code without a version.
    pub version: String,
}

impl fmt::Debug for Tasks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Tasks").field(&self.names()).finish()
    }
}

fn refused(kind: &str, name: &str) -> Error {
    Error::new(
        ErrorKind::InvalidValue,
        format!("The {kind} '{name}' has a wrong name, or it is there already."),
    )
}
