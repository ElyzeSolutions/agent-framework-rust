//! What the screen knows about an entity.

use agent_framework_core::types::JsonMap;
use serde::Serialize;
use serde_json::Value;

/// Agent or workflow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EntityKind {
    /// An agent.
    Agent,
    /// A workflow.
    Workflow,
    /// A file that nobody read yet.
    Unknown,
}

impl EntityKind {
    /// The word on the screen.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Agent => "agent",
            Self::Workflow => "workflow",
            Self::Unknown => "unknown",
        }
    }
}

/// Where an entity comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EntitySource {
    /// The code of the program.
    InMemory,
    /// A file in the folder of the server.
    Directory,
}

/// A variable of the environment that an entity needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Variable {
    /// The name.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// The entity cannot run without it.
    pub required: bool,
    /// How a value looks.
    pub example: Option<String>,
}

/// The facts about an entity, in the form that the screen reads.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct EntityInfo {
    /// The id in its address.
    pub id: String,
    /// Agent or workflow.
    #[serde(rename = "type")]
    pub kind: EntityKind,
    /// The name for a person.
    pub name: String,
    /// What it is for.
    pub description: Option<String>,
    /// Always `agent_framework`.
    pub framework: &'static str,
    /// The names of the tools of an agent, or of the executors of a workflow.
    pub tools: Vec<String>,
    /// More facts.
    pub metadata: JsonMap,
    /// Where it comes from.
    pub source: EntitySource,
    /// The variables that it needs.
    pub required_env_vars: Option<Vec<Variable>>,
    /// The server can put it into the cloud.
    pub deployment_supported: bool,
    /// Why, or why not.
    pub deployment_reason: Option<String>,
    /// The instructions of an agent.
    pub instructions: Option<String>,
    /// The model of an agent.
    pub model: Option<String>,
    /// The same. The screen reads this name.
    pub model_id: Option<String>,
    /// The service of the model.
    pub chat_client_type: Option<String>,
    /// The context providers of an agent.
    pub context_provider: Option<Vec<String>>,
    /// The middleware of an agent. It has no names here.
    pub middleware: Option<Vec<String>>,
    /// The executors of a workflow.
    pub executors: Option<Vec<String>>,
    /// The graph of a workflow.
    pub workflow_dump: Option<Value>,
    /// The JSON schema of the input of a workflow.
    pub input_schema: Option<Value>,
    /// The name of its type.
    pub input_type_name: Option<String>,
    /// The executor that gets the input.
    pub start_executor_id: Option<String>,
}

impl EntityInfo {
    /// Facts with only the ones that each entity has.
    pub fn new(id: impl Into<String>, kind: EntityKind, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind,
            name: name.into(),
            description: None,
            framework: "agent_framework",
            tools: Vec::new(),
            metadata: JsonMap::new(),
            source: EntitySource::InMemory,
            required_env_vars: None,
            deployment_supported: false,
            deployment_reason: None,
            instructions: None,
            model: None,
            model_id: None,
            chat_client_type: None,
            context_provider: None,
            middleware: None,
            executors: None,
            workflow_dump: None,
            input_schema: None,
            input_type_name: None,
            start_executor_id: None,
        }
    }
}
