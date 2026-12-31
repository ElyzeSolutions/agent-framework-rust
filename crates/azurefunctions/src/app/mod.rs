//! The app: its agents, and the functions that the host sees.

mod agents;
mod plan;
mod settings;

pub use agents::AgentOptions;
pub use settings::{AppSettings, Configure};

pub(crate) use agents::HostedAgent;
pub(crate) use plan::Work;

use std::collections::BTreeMap;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;

use agent_framework_core::Agent;
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_durable::{AddressVersion, OrchestratedAgent, Tasks};

use crate::FunctionDefinition;
use crate::handler::AppHandler;

/// An Azure Functions app with durable agents.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use agent_framework_azurefunctions::{AppSettings, FunctionApp};
/// use agent_framework_core::Agent;
///
/// # async fn example(agent: Arc<dyn Agent>) -> Result<(), Box<dyn std::error::Error>> {
/// let mut app = FunctionApp::new(AppSettings::default());
/// app.add_agent(agent)?;
/// if std::env::args().nth(1).as_deref() == Some("write-functions") {
///     // Before the deployment: one folder with a `function.json` for each function.
///     app.write_functions(".".as_ref())?;
/// } else {
///     app.serve().await?;
/// }
/// # Ok(())
/// # }
/// ```
pub struct FunctionApp {
    settings: AppSettings,
    /// By name in small letters: the scheduler does not look at the case of a name.
    agents: BTreeMap<String, HostedAgent>,
    tasks: Tasks,
}

impl FunctionApp {
    /// An app without agents.
    #[must_use]
    pub fn new(settings: AppSettings) -> Self {
        mark_feature_used(features::AZUREFUNCTIONS);
        Self {
            settings,
            agents: BTreeMap::new(),
            tasks: Tasks::new(),
        }
    }

    /// Adds an agent with the settings of the app.
    ///
    /// # Errors
    ///
    /// As for [`Self::add_agent_with`].
    pub fn add_agent(&mut self, agent: Arc<dyn Agent>) -> Result<()> {
        self.add_agent_with(agent, AgentOptions::default())
    }

    /// Adds an agent with its own settings. The same agent with the same settings a second time changes nothing.
    ///
    /// # Errors
    ///
    /// The agent has no name. Its name is the one of another agent or function of the app, or the same agent is there with other
    /// settings. A setting is not valid.
    pub fn add_agent_with(&mut self, agent: Arc<dyn Agent>, options: AgentOptions) -> Result<()> {
        let new = HostedAgent::new(agent, options, &self.settings)?;
        let key = new.name.to_lowercase();
        if let Some(old) = self.agents.get(&key) {
            return old.check_same(&new);
        }
        // All checks come first: an error leaves the app as it was.
        self.check_functions(&new)?;
        new.register(&self.settings, &mut self.tasks)?;
        self.agents.insert(key, new);
        Ok(())
    }

    /// The agents, in alphabetical order.
    pub fn agents(&self) -> impl Iterator<Item = &Arc<dyn Agent>> {
        self.agents.values().map(|agent| &agent.agent)
    }

    /// The agent of the app with this name. Upper and lower case are the same.
    #[must_use]
    pub fn agent(&self, name: &str) -> Option<&Arc<dyn Agent>> {
        let found = self.agents.get(&name.to_lowercase());
        found.map(|agent| &agent.agent)
    }

    /// An agent of the app as a step of an orchestration. Give it to the code of the orchestration.
    ///
    /// Its new conversations have addresses of the first generation, as in Python, unless the app has only the second one.
    ///
    /// # Errors
    ///
    /// The app has no such agent.
    pub fn orchestrated_agent(&self, name: &str) -> Result<OrchestratedAgent> {
        let found = self.agents.get(&name.to_lowercase());
        let agent = found
            .ok_or_else(|| invalid(format!("Agent '{name}' is not registered with this app.")))?;
        let new = OrchestratedAgent::new(agent.name.as_str())?;
        // Without the older addresses in the app, nobody would do the work for them.
        let first = AddressVersion::V1.name(&agent.name)?;
        let entities = self.tasks.names().entities;
        let has_first = entities.iter().any(|one| one.eq_ignore_ascii_case(&first));
        Ok(if has_first {
            new
        } else {
            new.with_version(AddressVersion::V2)
        })
    }

    /// The settings.
    #[must_use]
    pub fn settings(&self) -> &AppSettings {
        &self.settings
    }

    /// The code that the app runs for the scheduler. Add orchestrations, steps and entities of the program here: the app makes a
    /// function for each name.
    pub fn tasks(&mut self) -> &mut Tasks {
        &mut self.tasks
    }

    /// All functions of the app.
    ///
    /// # Errors
    ///
    /// Two functions have the same name for the host, or a name is too long.
    pub fn functions(&self) -> Result<Vec<FunctionDefinition>> {
        let plan = self.plan()?;
        Ok(plan.into_iter().map(|(function, _)| function).collect())
    }

    /// Writes one folder with a `function.json` for each function. The host reads them when it starts, so they are a part of the
    /// deployment. A folder of a function that the app does not have any more stays: delete it.
    ///
    /// # Errors
    ///
    /// As for [`Self::functions`], or a file cannot be written.
    pub fn write_functions(&self, folder: &Path) -> io::Result<()> {
        for function in self.functions().map_err(io::Error::other)? {
            function.write(folder)?;
        }
        Ok(())
    }

    /// The running part of the app.
    ///
    /// # Errors
    ///
    /// As for [`Self::functions`].
    pub fn into_handler(self) -> Result<AppHandler> {
        let plan = self.plan()?;
        Ok(AppHandler::new(
            self.settings,
            self.agents,
            plan,
            self.tasks,
        ))
    }

    /// Answers the Functions host until it stops the program.
    ///
    /// # Errors
    ///
    /// As for [`Self::functions`], the program was not started by a Functions host, or the port cannot be used.
    pub async fn serve(self) -> Result<()> {
        self.into_handler()?.serve_host().await
    }
}

impl fmt::Debug for FunctionApp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FunctionApp")
            .field("settings", &self.settings)
            .field("agents", &self.agents.keys())
            .field("tasks", &self.tasks)
            .finish()
    }
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
