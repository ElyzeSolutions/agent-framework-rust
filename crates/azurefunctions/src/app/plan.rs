//! Which functions the app has, and what each of them does.

use std::collections::BTreeSet;

use agent_framework_core::types::Result;
use agent_framework_durable::AddressVersion;

use super::{FunctionApp, HostedAgent, invalid};
use crate::FunctionDefinition;
use crate::manifest::{function_name, prefixed_name};
use crate::mcp::agent_properties;

const HEALTH: &str = "health_check";

/// What a function does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Work {
    /// Runs an agent for a caller over HTTP.
    Run(String),
    /// Runs an agent as a tool.
    Tool(String),
    /// Says that the app is there.
    Health,
    Entity,
    Orchestration,
    /// Runs the step with this name.
    Activity(String),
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
