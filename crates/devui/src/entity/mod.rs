//! What the screen shows: agents and workflows.

mod describe;
mod flat;
mod folder;
mod info;
#[cfg(feature = "declarative")]
mod loader;
mod registry;
mod schema;

use std::any::Any;
use std::fmt;
use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Agent, BoxFuture, schema_of};
use agent_framework_workflows::{Workflow, WorkflowCheckpoint};
use schemars::JsonSchema;
use serde_json::Value;

use self::flat::flat_schema;

pub(crate) use folder::env_file;
pub use folder::{EntityLoader, FoundEntity, Look, find_entities};
pub use info::{EntityInfo, EntityKind, EntitySource, Variable};
#[cfg(feature = "declarative")]
pub use loader::{DefinitionLoader, Factories, Needs};
pub use registry::Registry;
pub use schema::{input_schema, select_input_type};

/// The thing that runs.
#[derive(Clone)]
pub enum EntityBody {
    /// An agent.
    Agent(Arc<dyn Agent>),
    /// A workflow.
    Workflow(Workflow),
}

type Hook = Arc<dyn Fn() -> BoxFuture<'static, Result<()>> + Send + Sync>;

/// An agent or a workflow for the screen, with what the screen shows about it.
///
/// It describes itself. Each method after [`agent`](Self::agent) and [`workflow`](Self::workflow) changes a part of that.
#[derive(Clone)]
pub struct Entity {
    pub(crate) body: EntityBody,
    pub(crate) shown: Shown,
    pub(crate) input: Option<Value>,
    pub(crate) answers: Vec<(String, Value)>,
    pub(crate) hooks: Vec<Hook>,
    /// The state of the workflow before its first run. The lock also makes sure that the workflow has one run at a time.
    pub(crate) first_checkpoint: Arc<tokio::sync::Mutex<Option<WorkflowCheckpoint>>>,
}

/// The parts that the screen shows.
#[derive(Clone, Default)]
pub(crate) struct Shown {
    pub id: Option<String>,
    pub name: Option<String>,
    pub description: Option<String>,
    pub instructions: Option<String>,
    pub model: Option<String>,
    pub client: Option<String>,
    pub providers: Vec<String>,
    pub metadata: JsonMap,
}

impl fmt::Debug for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Entity")
            .field("kind", &self.kind())
            .field("name", &self.shown.name)
            .finish_non_exhaustive()
    }
}

impl Entity {
    /// An agent. At the end the server closes the connections of its tools.
    pub fn agent<A: Agent + 'static>(agent: A) -> Self {
        let chat_agent = (&agent as &dyn Any).downcast_ref::<ChatAgent>().cloned();
        let shown = chat_agent.as_ref().map(describe::chat_agent);
        let entity = Self::with(
            EntityBody::Agent(Arc::new(agent)),
            shown.unwrap_or_default(),
        );
        // It ends the connections of its tools, for example to an MCP server.
        match chat_agent {
            Some(agent) => entity.cleanup(move || {
                let agent = agent.clone();
                async move { agent.close().await }
            }),
            None => entity,
        }
    }

    /// An agent that the program also uses elsewhere. The screen does not know its model and its instructions; tell it with
    /// [`model`](Self::model) and [`instructions`](Self::instructions).
    #[must_use]
    pub fn shared_agent(agent: Arc<dyn Agent>) -> Self {
        Self::with(EntityBody::Agent(agent), Shown::default())
    }

    /// A workflow. The screen shows the text of an error of its executors only when it was built with
    /// [`WorkflowBuilder::sensitive_data`](agent_framework_workflows::WorkflowBuilder::sensitive_data).
    #[must_use]
    pub fn workflow(workflow: Workflow) -> Self {
        Self::with(EntityBody::Workflow(workflow), Shown::default())
    }

    fn with(body: EntityBody, shown: Shown) -> Self {
        Self {
            body,
            shown,
            input: None,
            answers: Vec::new(),
            hooks: Vec::new(),
            first_checkpoint: Arc::default(),
        }
    }

    /// The id in the address of the entity. Without one, each start of the program makes a new id.
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.shown.id = Some(id.into());
        self
    }

    /// The name on the screen.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.shown.name = Some(name.into());
        self
    }

    /// The description on the screen.
    #[must_use]
    pub fn description(mut self, text: impl Into<String>) -> Self {
        self.shown.description = Some(text.into());
        self
    }

    /// The instructions that the screen shows. The run does not read them.
    #[must_use]
    pub fn instructions(mut self, text: impl Into<String>) -> Self {
        self.shown.instructions = Some(text.into());
        self
    }

    /// The model that the screen shows. The run does not read it.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.shown.model = Some(model.into());
        self
    }

    /// One more fact for the screen.
    #[must_use]
    pub fn metadata(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.shown.metadata.insert(name.into(), value.into());
        self
    }

    /// The type of the input of a workflow, so the screen shows a field for each part of it.
    #[must_use]
    pub fn input<T: JsonSchema>(self) -> Self {
        self.input_schema(schema_of::<T>())
    }

    /// The same with a JSON schema.
    #[must_use]
    pub fn input_schema(mut self, schema: Value) -> Self {
        self.input = Some(flat_schema(schema));
        self
    }

    /// The type of the answers to the questions with this type name, for a workflow. The name is the one of
    /// [`WorkflowData::data_type`](agent_framework_workflows::WorkflowData::data_type).
    #[must_use]
    pub fn answers<T: JsonSchema>(mut self, type_name: impl Into<String>) -> Self {
        self.answers
            .push((type_name.into(), flat_schema(schema_of::<T>())));
        self
    }

    /// Work for the end of the server, for example to close a connection. The hooks run in their order, and an error of one does not
    /// stop the others.
    #[must_use]
    pub fn cleanup<B>(mut self, hook: impl Fn() -> B + Send + Sync + 'static) -> Self
    where
        B: Future<Output = Result<()>> + Send + 'static,
    {
        self.hooks.push(Arc::new(move || Box::pin(hook())));
        self
    }

    /// Agent or workflow.
    #[must_use]
    pub const fn kind(&self) -> EntityKind {
        match &self.body {
            EntityBody::Agent(_) => EntityKind::Agent,
            EntityBody::Workflow(_) => EntityKind::Workflow,
        }
    }

    /// The thing that runs.
    #[must_use]
    pub const fn body(&self) -> &EntityBody {
        &self.body
    }

    /// The JSON schema of the answers to questions with this type name.
    pub(crate) fn answer_schema(&self, type_name: &str) -> Option<&Value> {
        let mut answers = self.answers.iter();
        answers.find_map(|(name, schema)| (name == type_name).then_some(schema))
    }

    /// Runs the hooks. A hook that does not end stops nobody for longer than ten seconds.
    pub(crate) async fn clean(&self, id: &str) {
        const LONGEST: std::time::Duration = std::time::Duration::from_secs(10);
        for hook in &self.hooks {
            match tokio::time::timeout(LONGEST, hook()).await {
                Ok(Ok(())) => tracing::debug!(entity_id = id, "a cleanup hook ran"),
                Ok(Err(error)) => {
                    tracing::warn!(entity_id = id, error = %log_text(&error), "a cleanup hook failed");
                }
                Err(_) => tracing::warn!(entity_id = id, "a cleanup hook did not end in time"),
            }
        }
    }
}
