//! Which functions the app has, and what each of them does.

use std::collections::BTreeSet;

use agent_framework_core::types::Result;
use agent_framework_durable::AddressVersion;
use agent_framework_durable::worker::TaskNames;

use super::{FunctionApp, HostedAgent, HostedWorkflow, invalid};
use crate::FunctionDefinition;
use crate::manifest::{function_name, prefixed_name};
use crate::mcp::{agent_properties, workflow_properties};

const HEALTH: &str = "health_check";

/// What a function does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Work {
    /// Runs an agent for a caller over HTTP.
    Run(String),
    /// Runs an agent as a tool.
    Tool(String),
    /// Answers a caller of a workflow over HTTP.
    Workflow(String, Route),
    /// Runs a workflow as a tool.
    WorkflowTool(String),
    /// Says that the app is there.
    Health,
    Entity,
    Orchestration,
    /// Runs the step with this name.
    Activity(String),
}

/// What a caller wants of a workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Start,
    Status,
    Respond,
}

impl Route {
    const ALL: [Self; 3] = [Self::Start, Self::Status, Self::Respond];

    /// The last part of the name of its function.
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Status => "status",
            Self::Respond => "respond",
        }
    }

    /// An executor with this id has the function that the route wants.
    pub(super) fn is_name(id: &str) -> bool {
        Self::ALL
            .iter()
            .any(|route| route.name().eq_ignore_ascii_case(id))
    }

    /// The method, and the address below the one of the workflow.
    fn address(self) -> (&'static str, &'static str) {
        match self {
            Self::Start => ("POST", "run"),
            Self::Status => ("GET", "status/{instanceId}"),
            Self::Respond => ("POST", "respond/{instanceId}/{requestId}"),
        }
    }
}

pub(crate) type Plan = Vec<(FunctionDefinition, Work)>;

impl FunctionApp {
    pub(super) fn plan(&self) -> Result<Plan> {
        let mut plan = Plan::new();
        if self.settings.health_check {
            let auth = self.settings.auth_level;
            let function = FunctionDefinition::http(HEALTH, "health", "GET", auth, false)?;
            plan.push((function, Work::Health));
        }
        for agent in self.agents.values() {
            plan.extend(self.agent_functions(agent)?);
        }
        for workflow in self.workflows.values() {
            plan.extend(self.workflow_functions(workflow)?);
        }
        let names = self.tasks.names();
        for name in names.entities {
            plan.push((FunctionDefinition::entity(&name)?, Work::Entity));
        }
        // The host knows no versions: one function has all versions of a name.
        for name in unique(names.orchestrations.into_iter().map(|one| one.name)) {
            let function = FunctionDefinition::orchestration(&name)?;
            plan.push((function, Work::Orchestration));
        }
        for name in unique(names.activities.into_iter().map(|one| one.name)) {
            plan.push((FunctionDefinition::activity(&name)?, Work::Activity(name)));
        }
        check(plan.iter().map(|(function, _)| function.name()))?;
        Ok(plan)
    }

    /// The functions of one agent, without the entity.
    fn agent_functions(&self, agent: &HostedAgent) -> Result<Plan> {
        let name = agent.name.as_str();
        let mut plan = Plan::new();
        if agent.http_endpoint {
            let function = FunctionDefinition::http(
                &prefixed_name("http", name),
                &format!("agents/{name}/run"),
                "POST",
                self.settings.auth_level,
                true,
            )?;
            plan.push((function, Work::Run(name.to_owned())));
        }
        if agent.mcp_tool {
            let function = FunctionDefinition::mcp_tool(
                &prefixed_name("mcptool", name),
                name,
                &agent.description(),
                &agent_properties(),
            )?;
            plan.push((function, Work::Tool(name.to_owned())));
        }
        Ok(plan)
    }

    /// The routes and the tool of one workflow.
    fn workflow_functions(&self, workflow: &HostedWorkflow) -> Result<Plan> {
        let name = workflow.name.as_str();
        let mut plan = Plan::new();
        for route in Route::ALL {
            let (method, address) = route.address();
            let function = FunctionDefinition::http(
                &workflow.route_function(route),
                &format!("workflow/{name}/{address}"),
                method,
                self.settings.auth_level,
                true,
            )?;
            plan.push((function, Work::Workflow(name.to_owned(), route)));
        }
        if workflow.mcp_tool {
            let function = FunctionDefinition::mcp_tool(
                &prefixed_name("mcptool", name),
                name,
                &workflow.description(),
                &workflow_properties(),
            )?;
            plan.push((function, Work::WorkflowTool(name.to_owned())));
        }
        Ok(plan)
    }

    /// The names of a new workflow for the host are free. `parts` are the names of its steps, agents and orchestrations. One that the
    /// scheduler knows already belongs to the same workflow, or the registration refuses it.
    pub(super) fn check_workflow(&self, new: &HostedWorkflow, parts: &TaskNames) -> Result<()> {
        let of = |names: &TaskNames| -> BTreeSet<(u8, String)> {
            let activities = names.activities.iter().map(|one| (0, &one.name));
            let orchestrations = names.orchestrations.iter().map(|one| (1, &one.name));
            let entities = names.entities.iter().map(|name| (2, name));
            let all = activities.chain(orchestrations).chain(entities);
            all.map(|(kind, name)| (kind, name.to_lowercase()))
                .collect()
        };
        let is_new = |work: &Work| !matches!(work, Work::Workflow(name, _) | Work::WorkflowTool(name) if name == &new.name);
        let plan = self.plan()?;
        // The earlier version has the same routes.
        let plan = plan.iter().filter(|(_, work)| is_new(work));
        let mut names: Vec<String> = plan.map(|(one, _)| one.name().to_owned()).collect();
        let routes = self.workflow_functions(new)?;
        names.extend(routes.iter().map(|(one, _)| one.name().to_owned()));
        let known = of(&self.tasks.names());
        let added = of(parts);
        names.extend(
            added
                .difference(&known)
                .map(|(_, name)| function_name(name)),
        );
        check(names.iter().map(String::as_str))
    }

    /// The names of a new agent for the host are free.
    pub(super) fn check_functions(&self, new: &HostedAgent) -> Result<()> {
        let plan = self.plan()?;
        let new_plan = self.agent_functions(new)?;
        let mut names: Vec<String> = Vec::new();
        for (function, _) in plan.iter().chain(&new_plan) {
            names.push(function.name().to_owned());
        }
        // The older address is never free for something else, so that the program can go on with old conversations later.
        names.push(function_name(&AddressVersion::V1.name(&new.name)?));
        if self.settings.address_version == AddressVersion::V2 {
            names.push(function_name(&AddressVersion::V2.name(&new.name)?));
        }
        check(names.iter().map(String::as_str))
    }
}

fn unique(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut known = BTreeSet::new();
    names
        .filter(|name| known.insert(name.to_lowercase()))
        .collect()
}

/// The host does not look at the case of a name.
fn check<'a>(names: impl Iterator<Item = &'a str>) -> Result<()> {
    let mut known = BTreeSet::new();
    for name in names {
        if !known.insert(name.to_lowercase()) {
            return Err(invalid(format!(
                "Two functions of the app have the name '{name}'. Letters, digits, '_' and '-' of a name must make it different."
            )));
        }
    }
    Ok(())
}
