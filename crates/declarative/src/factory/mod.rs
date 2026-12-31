//! Makes an agent from a definition.

mod client;
mod file;
mod options;
mod tools;

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ChatClient, Tool};

pub use client::ClientRequest;
pub(crate) use file::read_yaml;

use crate::definition::{AgentDefinition, AllowedValues, ConnectionDefinition, Definition};
use crate::value::Value;

type MakeClient = Arc<dyn Fn(&ClientRequest) -> Result<Arc<dyn ChatClient>> + Send + Sync>;

/// The provider of a definition that names none.
const DEFAULT_PROVIDER: &str = "Foundry";

/// Makes agents from definitions. It holds everything that a definition can name: clients, connections, tools and values.
///
/// A name that is not here is an error or, for a function, a tool without code. So a definition reaches only what the program gave.
///
/// ```
/// use agent_framework_core::Agent as _;
/// use agent_framework_declarative::AgentFactory;
/// use agent_framework_testkit::FakeClient;
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let factory = AgentFactory::new().client(FakeClient::default());
/// let agent = factory.agent_from_yaml("
/// kind: Prompt
/// name: Helper
/// instructions: Answer in one sentence.
/// ")?;
/// assert_eq!(&*agent.info().name.clone().unwrap_or_default(), "Helper");
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct AgentFactory {
    client: Option<Arc<dyn ChatClient>>,
    providers: BTreeMap<String, MakeClient>,
    default_provider: String,
    connections: BTreeMap<String, ConnectionDefinition>,
    tools: BTreeMap<String, Tool>,
    allowed: AllowedValues,
}

impl Default for AgentFactory {
    fn default() -> Self {
        Self {
            client: None,
            providers: BTreeMap::new(),
            default_provider: DEFAULT_PROVIDER.to_owned(),
            connections: BTreeMap::new(),
            tools: BTreeMap::new(),
            allowed: AllowedValues::none(),
        }
    }
}

impl AgentFactory {
    /// A factory without anything that a definition can name.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the client for definitions that name no provider or no model.
    #[must_use]
    pub fn client(self, client: impl ChatClient + 'static) -> Self {
        self.shared_client(Arc::new(client))
    }

    /// The same as [`Self::client`] with a client that others use too.
    #[must_use]
    pub fn shared_client(mut self, client: Arc<dyn ChatClient>) -> Self {
        self.client = Some(client);
        self
    }

    /// Adds a provider under the name that a definition uses: `OpenAI`, or `OpenAI.Responses` for one interface of it. The function
    /// makes the client. A second provider with the same name takes the place of the first one.
    ///
    /// An address, a key or a connection that the definition gives and the function does not read is an error, so nothing is ignored in
    /// silence.
    #[must_use]
    pub fn provider(
        mut self,
        name: impl Into<String>,
        make: impl Fn(&ClientRequest) -> Result<Arc<dyn ChatClient>> + Send + Sync + 'static,
    ) -> Self {
        self.providers.insert(name.into(), Arc::new(make));
        self
    }

    /// Sets the provider for definitions with a model and without a provider. It is `Foundry` at the start.
    #[must_use]
    pub fn default_provider(mut self, name: impl Into<String>) -> Self {
        self.default_provider = name.into();
        self
    }

    /// Adds a connection that a definition can name with `kind: reference`.
    #[must_use]
    pub fn connection(mut self, name: impl Into<String>, connection: ConnectionDefinition) -> Self {
        self.connections.insert(name.into(), connection);
        self
    }

    /// Adds the code for a function under the name that a definition uses in `bindings`. A function without bindings gets the code with
    /// its own name.
    ///
    /// The tool keeps its approval, its limits and its counters. The definition can only give it another name, description and schema.
    #[must_use]
    pub fn binding(mut self, name: impl Into<String>, tool: Tool) -> Self {
        self.tools.insert(name.into(), tool);
        self
    }

    /// Sets the values that a definition can read as `=Env.NAME`. Without them it can read none.
    #[must_use]
    pub fn allowed_values(mut self, allowed: AllowedValues) -> Self {
        self.allowed = allowed;
        self
    }

    /// The names of the values that a definition can read.
    pub fn allowed_names(&self) -> impl Iterator<Item = &str> {
        self.allowed.names()
    }

    /// The names of the providers.
    pub fn provider_names(&self) -> impl Iterator<Item = &str> {
        self.providers.keys().map(String::as_str)
    }

    /// Makes an agent from a YAML text.
    ///
    /// # Errors
    ///
    /// The text is no YAML, or as for [`Self::builder`].
    pub fn agent_from_yaml(&self, yaml: &str) -> Result<ChatAgent> {
        self.agent_from_value(&crate::from_yaml(yaml)?)
    }

    /// Makes an agent from the values of a definition.
    ///
    /// # Errors
    ///
    /// The values are no definition of an agent, or as for [`Self::builder`].
    pub fn agent_from_value(&self, value: &Value) -> Result<ChatAgent> {
        self.agent(&self.definition(value)?)
    }

    /// Makes an agent from a YAML file in UTF-8. The path comes from the program, never from a definition.
    ///
    /// # Errors
    ///
    /// The file cannot be read, or as for [`Self::agent_from_yaml`].
    pub async fn agent_from_file(&self, path: impl AsRef<Path>) -> Result<ChatAgent> {
        let yaml = read_yaml(path.as_ref(), "YAML file not found at path").await?;
        self.agent_from_yaml(&yaml)
    }

    /// Makes an agent from a definition.
    ///
    /// # Errors
    ///
    /// As for [`Self::builder`], or the options do not fit together.
    pub fn agent(&self, definition: &AgentDefinition) -> Result<ChatAgent> {
        self.builder(definition)?.build()
    }

    /// Reads a definition of an agent. It makes nothing.
    ///
    /// # Errors
    ///
    /// The values are no definition of an agent.
    pub fn definition(&self, value: &Value) -> Result<AgentDefinition> {
        match Definition::from_value(value, &self.allowed)? {
            Some(Definition::Agent(agent)) => Ok(*agent),
            _ => Err(only_agents()),
        }
    }

    /// Starts an agent from a definition. The program can add what a definition cannot say, for example middleware or a memory.
    ///
    /// # Errors
    ///
    /// The definition is of another kind, it names a provider or a connection that is not here, it has a tool or an option that is not
    /// supported, or there is no client for it.
    pub fn builder(&self, definition: &AgentDefinition) -> Result<ChatAgentBuilder> {
        if !definition.is_prompt() {
            return Err(only_agents());
        }
        let (client, model) = self.client_for(definition.model.as_ref())?;
        let mut options = options::chat_options(definition.model.as_ref())?;
        options.model = options.model.or(model);
        options.tools = self.tools_of(&definition.tools)?;
        if let Some(schema) = &definition.output_schema
            && !schema.properties.is_empty()
        {
            options.response_format = Some(schema.to_response_format());
        }
        if definition.additional_instructions.is_some() || definition.template.is_some() {
            tracing::warn!(
                "The template and the additional instructions of a definition have no effect"
            );
        }
        let mut agent = ChatAgent::builder_with(client).options(&options);
        if let Some(name) = &definition.name {
            agent = agent.name(name.as_str());
        }
        if let Some(description) = &definition.description {
            agent = agent.description(description.as_str());
        }
        if let Some(instructions) = &definition.instructions {
            agent = agent.instructions(instructions.as_str());
        }
        mark_feature_used(features::DECLARATIVE_AGENT);
        Ok(agent)
    }
}

fn only_agents() -> Error {
    failure("Only definitions for a PromptAgent are supported for agent creation.")
}

/// A definition that no agent can come from.
fn failure(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::Agent, text)
}

/// Only names, because a connection can hold a key.
impl fmt::Debug for AgentFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentFactory")
            .field("has_client", &self.client.is_some())
            .field("providers", &self.providers.keys())
            .field("default_provider", &self.default_provider)
            .field("connections", &self.connections.keys())
            .field("bindings", &self.tools.keys())
            .field("allowed_values", &self.allowed)
            .finish()
    }
}
