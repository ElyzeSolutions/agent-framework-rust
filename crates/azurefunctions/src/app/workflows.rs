//! One workflow of the app.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::types::Result;
use agent_framework_durable::names::{orchestration_name, scoped_executor_id};
use agent_framework_durable::workflow::StatusLimit;
use agent_framework_durable::{AddressVersion, DurableWorkflow, Tasks};
use agent_framework_workflows::{DataValue, Executor, Workflow};

use super::plan::Route;
use super::settings::Configure;
use super::{AppSettings, invalid};

/// The settings of one workflow.
#[derive(Clone, Default)]
pub struct WorkflowOptions {
    /// The version of the workflow and of all workflows inside. Give a changed workflow a new one, and keep the old one in the app until
    /// its runs ended. The `host.json` then needs `"versionMatchStrategy": "None"` for `durableTask`, as [`host_json`](crate::host_json)
    /// writes it: else the runs never begin.
    pub version: String,
    /// The workflow is a tool of the MCP server of the app. Default: no.
    pub mcp_tool: bool,
    /// The durable settings of the agents in the workflow and in all workflows inside, in the place of
    /// [`AppSettings::workflow_agents`].
    pub configure: Option<Configure>,
    /// The app also goes on with the runs of an older program, whose names are of the first generation. This is for an app with
    /// [`AddressVersion::V2`]. Without it, the older program must do the work until its runs ended. Use it with the
    /// [`version`](Self::version) that these runs have: it is empty for a program without versions.
    pub old_runs: bool,
    /// The names of the workflows that another workflow of the app has, too, and that come from the same function. See
    /// [`DurableWorkflow::sharing`].
    pub shared: Vec<String>,
}

impl fmt::Debug for WorkflowOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowOptions")
            .field("version", &self.version)
            .field("mcp_tool", &self.mcp_tool)
            .field("configure", &self.configure.is_some())
            .field("old_runs", &self.old_runs)
            .field("shared", &self.shared)
            .finish()
    }
}

/// A workflow with the settings that it has in the app.
#[derive(Clone)]
pub(crate) struct HostedWorkflow {
    pub(crate) name: String,
    /// The version that new runs have.
    pub(crate) version: String,
    /// The generations of the names that its runs have, first the one of new runs.
    pub(crate) generations: Vec<AddressVersion>,
    /// Each version in the app.
    pub(super) versions: Vec<String>,
    pub(crate) mcp_tool: bool,
    /// The first executor takes a text. If not, a text of a tool can be JSON.
    pub(crate) takes_text: bool,
    description: Option<String>,
    /// One of the executors has the name of a route.
    has_route_name: bool,
}

/// The agents in a workflow and in all workflows inside, by the name that their conversations have.
pub(super) type InnerAgents = BTreeMap<String, Arc<dyn Agent>>;

impl HostedWorkflow {
    pub(super) fn new(workflow: &Workflow, options: WorkflowOptions, app: &AppSettings) -> Self {
        let graph = workflow.graph();
        let start = graph.executor(workflow.start_id());
        let text = DataValue::new(String::new());
        let ids = graph.executors().iter().map(Executor::id);
        Self {
            name: workflow.name().to_owned(),
            generations: generations(&options, app),
            versions: vec![options.version.clone()],
            version: options.version,
            mcp_tool: options.mcp_tool,
            takes_text: start.is_some_and(|start| start.agent().is_some() || start.can_take(&text)),
            description: workflow.description().map(str::to_owned),
            has_route_name: { ids }.any(Route::is_name),
        }
    }

    /// Takes the versions of the workflow that is there with the same name.
    pub(super) fn follow(&mut self, old: &Self) -> Result<()> {
        if self.name != old.name {
            return Err(invalid(format!(
                "The app has the workflow '{}', and '{}' is the same name for the scheduler: it compares names case-insensitively.",
                old.name, self.name
            )));
        }
        if old.versions.contains(&self.version) {
            return Err(invalid(format!(
                "The workflow '{}' is already registered with this version. Give a changed workflow another version.",
                self.name
            )));
        }
        self.versions.extend(old.versions.iter().cloned());
        for one in &old.generations {
            if !self.generations.contains(one) {
                self.generations.push(*one);
            }
        }
        self.has_route_name |= old.has_route_name;
        Ok(())
    }

    /// The name of the function for `start`, `status` or `respond`. A step of the workflow can have this name already.
    pub(super) fn route_function(&self, route: Route) -> String {
        let prefix = if self.has_route_name { "http-" } else { "" };
        format!("{prefix}dafx-{}-{}", self.name, route.name())
    }

    /// The text for the user of the tool.
    pub(crate) fn description(&self) -> String {
        let text = self.description.as_deref();
        let text = text.filter(|text| !text.trim().is_empty());
        text.map_or_else(|| format!("Run the {} workflow", self.name), str::to_owned)
    }
}

fn generations(options: &WorkflowOptions, app: &AppSettings) -> Vec<AddressVersion> {
    let is_second = app.address_version == AddressVersion::V2;
    let old = (options.old_runs && is_second).then_some(AddressVersion::V1);
    std::iter::once(app.address_version).chain(old).collect()
}

/// The host ends a run whose status is larger.
const HOST_STATUS: StatusLimit = StatusLimit::Utf16(16 * 1024);

/// The durable forms of the workflow for the worker of the app, one for each generation of names.
pub(super) fn durable(
    make: impl Fn() -> Result<Workflow> + Send + Sync + 'static,
    options: &WorkflowOptions,
    app: &AppSettings,
) -> Result<(Vec<DurableWorkflow>, Workflow)> {
    let workflow = make()?;
    // Before the agents: their settings are not for a workflow that cannot come in.
    check_name(&workflow, app)?;
    let durable = DurableWorkflow::new(make)?
        .with_version(options.version.as_str())
        .without_events()
        .with_status_limit(HOST_STATUS);
    let durable = options
        .shared
        .iter()
        .fold(durable, DurableWorkflow::sharing);
    let configure = options.configure.as_ref();
    let configure = configure
        .or(app.workflow_agents.as_ref())
        .or(app.configure.as_ref())
        .cloned();
    let durable = match configure {
        Some(configure) => durable.with_agents(move |agent| configure(agent)),
        None => durable,
    };
    let all = generations(options, app).into_iter();
    let all = all.map(|one| durable.clone().with_address(one));
    Ok((all.collect(), workflow))
}

fn check_name(workflow: &Workflow, app: &AppSettings) -> Result<()> {
    orchestration_name(workflow.name(), app.address_version)?;
    let name = workflow.name().to_lowercase();
    // `v2-x` of the first generation has the address of `x` of the second one.
    if app.address_version == AddressVersion::V2 && name.starts_with("v2-") {
        return Err(invalid(
            "The name of a workflow must not start with 'v2-' in an app with addresses of the second generation.",
        ));
    }
    let executors = workflow.graph().executors();
    let mut inner = executors.iter().filter_map(Executor::workflow);
    inner.try_for_each(|inner| check_name(inner, app))
}

pub(super) fn collect_agents(workflow: &Workflow, found: &mut InnerAgents) {
    for executor in workflow.graph().executors() {
        if let Some(agent) = executor.agent().filter(|_| executor.agent_view().is_some()) {
            let name = scoped_executor_id(workflow.name(), executor.id());
            found.insert(name, Arc::clone(agent));
        }
        if let Some(inner) = executor.workflow() {
            collect_agents(inner, found);
        }
    }
}

pub(super) fn register(forms: &[DurableWorkflow], tasks: &mut Tasks) -> Result<()> {
    forms.iter().try_for_each(|one| one.clone().register(tasks))
}
