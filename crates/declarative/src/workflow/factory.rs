//! Makes workflows from definitions.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::telemetry::{Telemetry, features};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent, Tool, share};
use agent_framework_workflows::{CheckpointStorage, Workflow, WorkflowSpan};

use super::check::check;
use super::definition::{WorkflowDefinition, failure};
use super::node::Shared;
use super::plan::plan;
use super::services::Services;
use crate::definition::AllowedValues;
use crate::factory::{AgentFactory, read_yaml};
use crate::formula::{FormulaClock, FormulaLimits, FormulaRandom};
use crate::http::HttpRequestHandler;
use crate::mcp::McpToolHandler;
use crate::state::StateLimits;
use crate::value::Value;

/// Makes workflows from definitions. It holds everything that a definition can name: agents, tools and values.
///
/// ```
/// use agent_framework_declarative::WorkflowFactory;
///
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> agent_framework_core::types::Result<()> {
/// let workflow = WorkflowFactory::new().workflow_from_yaml("
/// name: greeting
/// actions:
///   - kind: SetVariable
///     variable: Local.greeting
///     value: =Concatenate(\"Hello \", Workflow.Inputs.name)
///   - kind: SendActivity
///     activity: =Local.greeting
/// ")?;
/// let input = serde_json::json!({"name": "Ada"});
/// let result = workflow.run(input).await?;
/// assert_eq!(result.outputs::<String>(), ["Hello Ada"]);
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Default)]
pub struct WorkflowFactory {
    agents: BTreeMap<String, Arc<dyn Agent>>,
    tools: BTreeMap<String, Tool>,
    agent_factory: AgentFactory,
    agent_files: BTreeMap<String, String>,
    agent_folder: Option<PathBuf>,
    http: Option<Arc<dyn HttpRequestHandler>>,
    mcp: Option<Arc<dyn McpToolHandler>>,
    checkpoints: Option<Arc<dyn CheckpointStorage>>,
    max_iterations: Option<usize>,
    telemetry: Option<Telemetry>,
    hidden_spans: Vec<WorkflowSpan>,
    allowed: AllowedValues,
    limits: StateLimits,
    formulas: FormulaLimits,
    clock: Option<FormulaClock>,
    random: Option<FormulaRandom>,
}

impl WorkflowFactory {
    /// A factory without anything that a definition can name.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an agent under the name that actions use. It wins over an agent of the definition with the same name.
    #[must_use]
    pub fn agent(mut self, name: impl Into<String>, agent: impl Agent + 'static) -> Self {
        self.agents.insert(name.into(), share(agent, |it| it));
        self
    }

    /// Sets the factory for the agents that a definition describes itself.
    #[must_use]
    pub fn agent_factory(mut self, factory: AgentFactory) -> Self {
        self.agent_factory = factory;
        self
    }

    /// Adds the text of a file that a definition can name with `file`. Nothing is read from the disk for it.
    #[must_use]
    pub fn agent_file(mut self, name: impl Into<String>, yaml: impl Into<String>) -> Self {
        self.agent_files.insert(name.into(), yaml.into());
        self
    }

    /// Allows [`Self::workflow_from_file`] to read the agents that a definition names with `file` from this folder and the folders in it.
    /// Without a folder a definition can name only the texts of [`Self::agent_file`].
    #[must_use]
    pub fn agent_folder(mut self, folder: impl Into<PathBuf>) -> Self {
        self.agent_folder = Some(folder.into());
        self
    }

    /// Adds a tool under the name that `InvokeFunctionTool` uses.
    #[must_use]
    pub fn tool(mut self, name: impl Into<String>, tool: Tool) -> Self {
        self.tools.insert(name.into(), tool);
        self
    }

    /// Sets what sends the requests of `HttpRequestAction`. Without it no definition can have this action.
    #[must_use]
    pub fn http_request_handler(mut self, handler: impl HttpRequestHandler + 'static) -> Self {
        self.http = Some(share(handler, |it| it));
        self
    }

    /// Sets what runs the calls of `InvokeMcpTool`. Without it no definition can have this action.
    #[must_use]
    pub fn mcp_tool_handler(mut self, handler: impl McpToolHandler + 'static) -> Self {
        self.mcp = Some(share(handler, |it| it));
        self
    }

    /// Saves each round of the workflows there.
    #[must_use]
    pub fn checkpoints(mut self, storage: Arc<dyn CheckpointStorage>) -> Self {
        self.checkpoints = Some(storage);
        self
    }

    /// Sets the most rounds of one run. It wins over `maxTurns` of a definition.
    #[must_use]
    pub fn max_iterations(mut self, rounds: usize) -> Self {
        self.max_iterations = Some(rounds);
        self
    }

    /// Uses these switches for the spans of the build, of each run, and of the agents in it. Without it the switches of the process
    /// count.
    #[must_use]
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = Some(telemetry);
        self
    }

    /// Leaves out one kind of the spans of a workflow.
    #[must_use]
    pub fn hide_span(mut self, kind: WorkflowSpan) -> Self {
        self.hidden_spans.push(kind);
        self
    }

    /// Sets the values that a definition can read as `=Env.NAME`. Without them it can read none.
    #[must_use]
    pub fn allowed_values(mut self, allowed: AllowedValues) -> Self {
        self.allowed = allowed;
        self
    }

    /// Sets how large the state of a workflow can be.
    #[must_use]
    pub fn limits(mut self, limits: StateLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Sets how large the formulas of the actions can be, also the ones in a text: `{Upper(Local.name)}`. A larger one is a warning at the
    /// build, and an error when the workflow gets to the action, as each formula that cannot be read.
    #[must_use]
    pub fn formula_limits(mut self, limits: FormulaLimits) -> Self {
        self.formulas = limits;
        self
    }

    /// Sets the clock and the time zone of the formulas: `Now()`, `Today()` and each text with a zone. The default is the machine, and a
    /// server often has the zone UTC.
    #[must_use]
    pub fn formula_clock(mut self, clock: FormulaClock) -> Self {
        self.clock = Some(clock);
        self
    }

    /// Sets the random numbers of the formulas: `Rand()`, `RandBetween()`, `Shuffle()` and `GUID()`. Each run starts at the place that they
    /// have now, so with [`FormulaRandom::seeded`] all runs choose the same values, for example in a test. Without this each run has its own
    /// numbers.
    ///
    /// In both cases a run that goes on from a checkpoint chooses the same values as before.
    #[must_use]
    pub fn formula_random(mut self, random: FormulaRandom) -> Self {
        self.random = Some(random);
        self
    }

    /// The names of the agents that the program gave.
    pub fn agent_names(&self) -> impl Iterator<Item = &str> {
        self.agents.keys().map(String::as_str)
    }

    /// The names of the tools.
    pub fn tool_names(&self) -> impl Iterator<Item = &str> {
        self.tools.keys().map(String::as_str)
    }

    /// Makes a workflow from a YAML text.
    ///
    /// # Errors
    ///
    /// The text is no YAML or no workflow, or as for [`Self::workflow`].
    pub fn workflow_from_yaml(&self, yaml: &str) -> Result<Workflow> {
        self.workflow(&WorkflowDefinition::from_yaml(yaml)?)
    }

    /// Makes a workflow from the values of a definition.
    ///
    /// # Errors
    ///
    /// The values are no workflow, or as for [`Self::workflow`].
    pub fn workflow_from_value(&self, value: &Value) -> Result<Workflow> {
        self.workflow(&WorkflowDefinition::from_value(value)?)
    }

    /// Makes a workflow from a YAML file in UTF-8. The path comes from the program, never from a definition.
    ///
    /// # Errors
    ///
    /// The file, or the file of an agent, cannot be read, or as for [`Self::workflow_from_yaml`].
    pub async fn workflow_from_file(&self, path: impl AsRef<Path>) -> Result<Workflow> {
        let yaml = read_yaml(path.as_ref(), "Workflow YAML file not found").await?;
        let definition = WorkflowDefinition::from_yaml(&yaml)?;
        let Some(folder) = &self.agent_folder else {
            return self.workflow(&definition);
        };
        let mut factory = self.clone();
        for (name, agent) in definition.agents() {
            let file = agent.get("file").and_then(Value::as_text);
            let Some(file) = file.filter(|file| !factory.agent_files.contains_key(*file)) else {
                continue;
            };
            if factory.agents.contains_key(name) {
                continue;
            }
            let text = read_inside(folder, file).await;
            let text = text.map_err(|error| about_agent(name, error))?;
            factory.agent_files.insert(file.to_owned(), text);
        }
        factory.workflow(&definition)
    }

    /// Makes a workflow from a definition.
    ///
    /// # Errors
    ///
    /// An action has a mistake or names something that this factory does not have, or an agent of the definition cannot be made.
    pub fn workflow(&self, definition: &WorkflowDefinition) -> Result<Workflow> {
        let mut agents = self.agents.clone();
        for (name, agent) in definition.agents() {
            if !agents.contains_key(name) {
                let made = self.make_agent(agent);
                let made = made.map_err(|error| about_agent(name, error))?;
                agents.insert(name.clone(), made);
            }
        }
        let services = Services {
            agents: Arc::new(agents),
            tools: Arc::new(self.tools.clone()),
            http: self.http.clone(),
            mcp: self.mcp.clone(),
            formulas: self.formulas,
        };
        self.build(definition, &services).map_err(|error| {
            let text = format!("Failed to build graph-based workflow: {error}");
            Error::new(error.kind(), text).with_source(error)
        })
    }

    fn build(&self, definition: &WorkflowDefinition, services: &Services) -> Result<Workflow> {
        let rounds = match self.max_iterations {
            Some(0) => {
                let text = "Invalid max_iterations/maxTurns value: 0. Expected a positive integer.";
                return Err(failure(text));
            }
            Some(rounds) => Some(rounds),
            None => definition.max_turns()?,
        };
        check(definition.actions())?;
        let shared = Shared {
            limits: self.limits,
            values: self.allowed.clone(),
            clock: self
                .clock
                .clone()
                .unwrap_or_else(|| FormulaClock::system().clone()),
            random: self.random.clone(),
        };
        plan(definition.actions(), &shared, services, |mut builder| {
            builder = builder
                .name(definition.name())
                .feature(features::DECLARATIVE_WORKFLOW);
            if let Some(description) = definition.description() {
                builder = builder.description(description);
            }
            if let Some(rounds) = rounds {
                builder = builder.max_iterations(rounds);
            }
            if let Some(telemetry) = &self.telemetry {
                builder = builder.telemetry(telemetry.clone());
            }
            for kind in &self.hidden_spans {
                builder = builder.hide_span(*kind);
            }
            match &self.checkpoints {
                Some(storage) => builder.checkpoints(Arc::clone(storage)),
                None => builder,
            }
        })
    }

    fn make_agent(&self, definition: &Value) -> Result<Arc<dyn Agent>> {
        if let Some(file) = definition.get("file") {
            let name = file.as_text().unwrap_or_default();
            let text = self.agent_files.get(name).ok_or_else(|| {
                failure(format!(
                    "The program did not allow the file '{name}'. Add its text with `agent_file`, or allow a folder with `agent_folder` and use `workflow_from_file`"
                ))
            })?;
            return Ok(Arc::new(self.agent_factory.agent_from_yaml(text)?));
        }
        if definition.get("kind").is_some() {
            return Ok(Arc::new(self.agent_factory.agent_from_value(definition)?));
        }
        Err(failure(if definition.get("connection").is_some() {
            "Connection-based agents must be provided via the 'agents' parameter. Create the agent using the appropriate client and pass it to WorkflowFactory."
        } else {
            "Invalid agent definition. Expected 'file', 'kind', or 'connection'"
        }))
    }
}

fn about_agent(name: &str, error: Error) -> Error {
    let text = format!("Failed to create agent '{name}': {error}");
    Error::new(ErrorKind::Workflow, text).with_source(error)
}

/// Reads a file that a definition names. A path that leaves the folder is an error, also through a link.
async fn read_inside(folder: &Path, file: &str) -> Result<String> {
    let outside = || {
        failure(format!(
            "The file '{file}' is outside of the allowed folder"
        ))
    };
    let relative = Path::new(file);
    let is_plain = |part| matches!(part, Component::Normal(_) | Component::CurDir);
    if file.is_empty() || !relative.components().all(is_plain) {
        return Err(outside());
    }
    let (folder, path) = (folder.to_owned(), folder.join(relative));
    let real = tokio::task::spawn_blocking(move || {
        let path = std::fs::canonicalize(path)?;
        std::io::Result::Ok(
            path.starts_with(std::fs::canonicalize(folder)?)
                .then_some(path),
        )
    });
    let real = real.await.map_err(Error::other)?;
    let real = real.map_err(|error| {
        failure(format!("YAML file not found at path: {file}")).with_source(error)
    })?;
    read_yaml(&real.ok_or_else(outside)?, "YAML file not found at path").await
}

/// Only names, because an agent and its client can hold a key.
impl fmt::Debug for WorkflowFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WorkflowFactory")
            .field("agents", &self.agents.keys())
            .field("tools", &self.tools.keys())
            .field("agent_files", &self.agent_files.keys())
            .field("agent_folder", &self.agent_folder)
            .field("max_iterations", &self.max_iterations)
            .field("allowed_values", &self.allowed)
            .field("limits", &self.limits)
            .field("formula_limits", &self.formulas)
            .field("formula_clock", &self.clock)
            .field("formula_random", &self.random)
            .finish_non_exhaustive()
    }
}
