//! Gives a workflow to a worker.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{SubWorkflow, SubWorkflowRequest, Workflow, WorkflowData as _};

use super::flow::{self, Plan};
use super::part::{Part, Taken};
use super::replay;
use super::room::StatusLimit;
use super::step::{ExecutorStep, Make};
use crate::entity::DurableAgent;
use crate::invalid;
use crate::names::{
    AddressVersion, activity_name, check_executor_id, orchestration_name, scoped_executor_id,
};
use crate::worker::Tasks;

type Adapt = Arc<dyn Fn(DurableAgent) -> DurableAgent + Send + Sync>;

/// A workflow whose runs are in the scheduler.
///
/// The name of the workflow, the ids of its executors and its edges must stay the same while runs are open. For a change, register
/// the new form with another [`version`](Self::with_version), and keep the old one until its runs ended.
#[derive(Clone)]
pub struct DurableWorkflow {
    make: Make,
    workflow: Workflow,
    version: String,
    address: AddressVersion,
    shows_events: bool,
    limit: StatusLimit,
    adapt: Option<Adapt>,
    shared: Vec<String>,
}

impl DurableWorkflow {
    /// A workflow that `make` builds. It runs here one time, and again before each step: so an executor keeps nothing of one run for
    /// another one. Make only the workflow there, and take large things like a client from outside. A step refuses a
    /// clone of a workflow that another step had: its executors would show the values of one person to the next one.
    ///
    /// # Errors
    ///
    /// The error of `make`.
    pub fn new(make: impl Fn() -> Result<Workflow> + Send + Sync + 'static) -> Result<Self> {
        Ok(Self {
            workflow: make()?,
            make: Arc::new(make),
            version: String::new(),
            address: AddressVersion::default(),
            shows_events: true,
            limit: StatusLimit::default(),
            adapt: None,
            shared: Vec::new(),
        })
    }

    /// Sets the version of the workflow and of all workflows inside. A client starts a run of one version.
    #[must_use]
    pub fn with_version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// Sets the generation of the names. The client needs the same one.
    #[must_use]
    pub fn with_address(mut self, address: AddressVersion) -> Self {
        self.address = address;
        self
    }

    /// Says that the workflow with this name is the same as the one that another `DurableWorkflow` brings to the worker. It is this
    /// workflow or one inside of it.
    ///
    /// Each function makes its own value of a workflow, and nothing tells whether two of them have the same code. So without this word the
    /// second one is refused. With it, the code of the first one runs for both. Use it only when one function makes both of them.
    #[must_use]
    pub fn sharing(mut self, name: impl Into<String>) -> Self {
        self.shared.push(name.into());
        self
    }

    /// Shows no events in the status, only the state and the open requests. This is for a host with little room for a status.
    #[must_use]
    pub fn without_events(mut self) -> Self {
        self.shows_events = false;
        self
    }

    /// Sets how large the status can be. Events go first, then the questions of the largest requests: they get
    /// [`CutData`](super::CutData), and a caller can answer them all the same.
    #[must_use]
    pub fn with_status_limit(mut self, limit: StatusLimit) -> Self {
        self.limit = limit;
        self
    }

    /// Changes the settings of the agents, for example their journal or how long a conversation stays. Their address and their old
    /// sessions are no such settings: they are a part of the workflow.
    ///
    /// Two versions of a workflow share the entity of an agent, and so do two workflows with the same one inside. Their settings must be
    /// the same. For that, make a journal and a listener outside of `adapt`, and give clones of them.
    #[must_use]
    pub fn with_agents(
        mut self,
        adapt: impl Fn(DurableAgent) -> DurableAgent + Send + Sync + 'static,
    ) -> Self {
        self.adapt = Some(Arc::new(adapt));
        self
    }

    /// Gives the workflow, its agents and all workflows inside to a worker.
    ///
    /// # Errors
    ///
    /// A name is not allowed, the worker has another workflow with one of the names, or a part of the workflow cannot be durable. Each
    /// call of [`new`](Self::new) makes another workflow, also with the same function, see [`sharing`](Self::sharing). Clones of one
    /// `DurableWorkflow` are the same.
    pub fn register(self, tasks: &mut Tasks) -> Result<()> {
        Self::register_all(&[self], tasks)
    }

    /// The same for several forms of a workflow, for example one for each generation of names. The worker gets all of them or none.
    ///
    /// # Errors
    ///
    /// As for [`register`](Self::register).
    pub fn register_all(forms: &[Self], tasks: &mut Tasks) -> Result<()> {
        // A refused workflow leaves nothing behind, so that a corrected one can come. So all names are looked at before the first is added.
        let mut taken = Taken::new(tasks);
        let mut new = Vec::new();
        for form in forms {
            for part in form.parts()? {
                new.extend(taken.take(part, tasks)?.map(|part| (form, part)));
            }
        }
        for (form, part) in new {
            form.add(part, tasks)?;
        }
        Ok(())
    }

    /// What the worker needs for the workflow and for all workflows inside.
    fn parts(&self) -> Result<Vec<Part>> {
        let mut found = BTreeMap::new();
        collect(&self.workflow, &mut found)?;
        for workflow in found.values() {
            check(workflow)?;
        }
        let is_there = |name: &&String| found.values().any(|one| one.name() == **name);
        if let Some(name) = self.shared.iter().find(|name| !is_there(name)) {
            return Err(invalid(format!(
                "The workflow '{}' shares '{name}', but it has no workflow with this name inside.",
                self.workflow.name()
            )));
        }
        let parts = found.into_values().map(|workflow| self.plan(workflow));
        parts.collect()
    }

    /// What the worker needs for one workflow.
    fn plan(&self, workflow: Workflow) -> Result<Part> {
        let name = workflow.name().to_owned();
        let (mut steps, mut agents) = (Vec::new(), Vec::new());
        for executor in workflow.graph().executors() {
            if executor.sub_workflow().is_some() {
                continue;
            }
            if let Some(agent) = executor.agent().filter(|_| executor.agent_view().is_some()) {
                let id = scoped_executor_id(&name, executor.id());
                let agent = DurableAgent::named(id, Arc::clone(agent))?;
                let agent = self.adapt.iter().fold(agent, |agent, adapt| adapt(agent));
                agents.push(agent.inside_workflow(self.address));
            } else {
                let step = ExecutorStep {
                    make: Arc::clone(&self.make),
                    workflow: name.clone(),
                    executor: executor.id().to_owned(),
                };
                steps.push((activity_name(&name, executor.id()), step));
            }
        }
        Ok(Part {
            orchestration: orchestration_name(&name, self.address)?,
            version: self.version.clone(),
            workflow,
            steps,
            agents,
            is_shared: self.shared.contains(&name),
        })
    }

    fn add(&self, part: Part, tasks: &mut Tasks) -> Result<()> {
        let workflow = part.workflow.clone();
        for (name, step) in part.steps {
            tasks.own_step(&name, &part.version, &workflow, step)?;
        }
        for agent in part.agents {
            tasks.own_agent(&part.orchestration, &agent)?;
        }
        let plan = Arc::new(Plan {
            workflow: part.workflow,
            version: self.version.clone(),
            address: self.address,
            shows_events: self.shows_events,
            limit: self.limit,
        });
        tasks.replayed(
            &part.orchestration,
            &part.version,
            workflow,
            move |request| {
                replay::turn(request, |replay, start| {
                    flow::run(Arc::clone(&plan), replay, start)
                })
            },
        )
    }
}

impl fmt::Debug for DurableWorkflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DurableWorkflow")
            .field("name", &self.workflow.name())
            .field("version", &self.version)
            .field("address", &self.address)
            .field("shows_events", &self.shows_events)
            .field("limit", &self.limit)
            .field("shared", &self.shared)
            .finish_non_exhaustive()
    }
}

/// Finds this workflow and all inside of it. The scheduler compares names without case.
///
/// One workflow can stand at several places. Two with an equal graph are still different, because nothing tells whether their executors
/// have the same code.
fn collect(workflow: &Workflow, found: &mut BTreeMap<String, Workflow>) -> Result<()> {
    let name = workflow.name().to_lowercase();
    if let Some(known) = found.get(&name) {
        if known.is_same(workflow) {
            return Ok(());
        }
        return Err(invalid(format!(
            "Two different workflows have the name '{}'. The scheduler finds a workflow by its name, so give one of them another name, or use one value of the workflow at both places.",
            workflow.name()
        )));
    }
    found.insert(name, workflow.clone());
    for executor in workflow.graph().executors() {
        if let Some(inner) = executor.workflow() {
            collect(inner, found)?;
        }
    }
    Ok(())
}

fn check(workflow: &Workflow) -> Result<()> {
    let executors = workflow.graph().executors();
    for executor in executors {
        check_executor_id(executor.id())?;
    }
    let keeps_requests = |inner: &SubWorkflow| !inner.propagates_requests();
    let has_inner = executors
        .iter()
        .filter_map(|executor| executor.sub_workflow());
    let has_inner = has_inner.into_iter().any(keeps_requests);
    let request = SubWorkflowRequest::data_type();
    let taker = executors
        .iter()
        .find(|executor| executor.input_types().contains(&request));
    match taker.filter(|_| has_inner) {
        // The run would wait for ever: the request goes to the client, and the executor never sees it.
        Some(executor) => Err(Error::new(
            ErrorKind::Unsupported,
            format!(
                "Executor '{}' answers the requests of an inner workflow. In a durable workflow only a client can answer them.",
                executor.id()
            ),
        )),
        None => Ok(()),
    }
}
