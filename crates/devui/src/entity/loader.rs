//! Loads agents and workflows from YAML files.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, Environment, Settings};
use agent_framework_declarative::{
    AgentFactory, AllowedValues, Value, WorkflowDefinition, WorkflowFactory, from_yaml,
};

use super::folder::{EntityLoader, Look, env_file};
use super::{Entity, EntityKind, Variable};

/// The larger file is no definition that a person wrote.
const LARGEST: u64 = 4 * 1024 * 1024;

/// What a definition asks for. The program decides what it gets.
#[derive(Debug)]
#[non_exhaustive]
pub struct Needs<'a> {
    /// The settings: the file `.env` beside the definition, or else of the folder above, and then the environment. `${NAME}` in the
    /// file reads only the file: it can come from somebody else, and it must not get a secret into an address.
    pub settings: &'a Settings,
    /// Only the values of the file `.env`.
    pub file: &'a Settings,
    /// The path of the file `.env`, when there is one.
    pub env_file: Option<&'a Path>,
    /// The names that the definition reads as `=Env.NAME`.
    pub names: BTreeSet<String>,
}

/// What a definition can use.
#[derive(Debug, Clone, Default)]
pub struct Factories {
    /// Makes the agents, also the ones inside of a workflow.
    pub agents: AgentFactory,
    /// Makes the workflows.
    pub workflows: WorkflowFactory,
}

type Make = dyn Fn(&Needs<'_>) -> Result<Factories> + Send + Sync;

/// Loads definitions of agents (`kind: Prompt`) and of workflows from YAML files.
///
/// ```
/// use agent_framework_declarative::AgentFactory;
/// use agent_framework_devui::{DefinitionLoader, Factories};
/// use agent_framework_testkit::FakeClient;
///
/// let loader = DefinitionLoader::new(|_needs| {
///     let agents = AgentFactory::new().client(FakeClient::default());
///     Ok(Factories { agents, ..Factories::default() })
/// });
/// ```
#[derive(Clone)]
pub struct DefinitionLoader {
    make: Arc<Make>,
    settings: Vec<String>,
}

impl std::fmt::Debug for DefinitionLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DefinitionLoader")
    }
}

impl DefinitionLoader {
    /// The function gives the clients, tools and values for one definition. It runs again at each load.
    pub fn new(make: impl Fn(&Needs<'_>) -> Result<Factories> + Send + Sync + 'static) -> Self {
        Self {
            make: Arc::new(make),
            settings: Vec::new(),
        }
    }

    /// The names of the variables that the clients read. After a deployment the developer reads that the app needs them.
    #[must_use]
    pub fn settings<T: Into<String>>(mut self, names: impl IntoIterator<Item = T>) -> Self {
        self.settings = names.into_iter().map(Into::into).collect();
        self
    }

    async fn read(&self, path: &Path) -> Result<Entity> {
        let definition = parse(path)?;
        let env_file = path.parent().and_then(env_file);
        let mut file = Settings::new("").with_environment(Environment::empty());
        if let Some(path) = &env_file {
            file = file.with_env_file(path)?;
        }
        let settings = file.clone().with_environment(Environment::process());
        let factories = (self.make)(&Needs {
            settings: &settings,
            file: &file,
            env_file: env_file.as_deref(),
            names: AllowedValues::names_in(&definition),
        })?;
        match kind_of(&definition) {
            Some(EntityKind::Agent) => {
                let agent = factories.agents.agent_from_value(&definition)?;
                Ok(Entity::agent(agent))
            }
            Some(_) => {
                let schema = WorkflowDefinition::from_value(&definition)?.input_schema();
                let mut factory = factories.workflows.agent_factory(factories.agents);
                if let Some(folder) = path.parent() {
                    factory = factory.agent_folder(folder);
                }
                let workflow = factory.workflow_from_file(path).await?;
                let entity = Entity::workflow(workflow);
                Ok(match schema {
                    Some(schema) => entity.input_schema(schema.into()),
                    None => entity,
                })
            }
            None => {
                let text = "The file is no definition of an agent or of a workflow.";
                Err(Error::new(ErrorKind::InvalidValue, text))
            }
        }
    }
}

impl EntityLoader for DefinitionLoader {
    fn look(&self, file: &Path) -> Option<Look> {
        let definition = parse(file).ok()?;
        let names = AllowedValues::names_in(&definition).into_iter();
        let variables = names.map(|name| Variable {
            description: format!("The definition reads it as Env.{name}."),
            name,
            required: true,
            example: None,
        });
        Some(Look {
            kind: kind_of(&definition)?,
            variables: variables.collect(),
        })
    }

    fn load<'a>(&'a self, file: &'a Path) -> BoxFuture<'a, Result<Entity>> {
        Box::pin(self.read(file))
    }

    fn settings(&self) -> Vec<String> {
        self.settings.clone()
    }
}

fn parse(path: &Path) -> Result<Value> {
    let unreadable = |error| {
        let text = "The file of the entity cannot be read.";
        Error::new(ErrorKind::Storage, text).with_source(error)
    };
    let size = std::fs::metadata(path).map_err(unreadable)?.len();
    if size > LARGEST {
        let text = format!("The file of the entity is larger than {LARGEST} bytes.");
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    from_yaml(&std::fs::read_to_string(path).map_err(unreadable)?)
}

/// A workflow has actions. An agent says its kind.
fn kind_of(definition: &Value) -> Option<EntityKind> {
    if WorkflowDefinition::from_value(definition).is_ok() {
        return Some(EntityKind::Workflow);
    }
    let kind = definition.get("kind")?.as_text()?;
    let is_agent = ["prompt", "agent"].contains(&kind.to_lowercase().as_str());
    is_agent.then_some(EntityKind::Agent)
}
