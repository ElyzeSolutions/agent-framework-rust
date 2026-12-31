//! An agent, and the manifest that offers one.

use agent_framework_core::types::Result;

use super::reader::{Fields, Part, Source, plain};
use super::{ModelDefinition, PropertySchema, Template, ToolDefinition, from_value, show_only};
use crate::value::Record;

/// The definition of an agent.
#[derive(Clone, PartialEq, Default)]
pub struct AgentDefinition {
    /// The kind. An agent with a model and instructions has the kind `Prompt`.
    pub kind: Option<String>,
    /// The name.
    pub name: Option<String>,
    /// The name for a person.
    pub display_name: Option<String>,
    /// What the agent does.
    pub description: Option<String>,
    /// Data of the author.
    pub metadata: Option<Record>,
    /// The values that the agent gets.
    pub input_schema: Option<PropertySchema>,
    /// The values that the agent gives.
    pub output_schema: Option<PropertySchema>,
    /// The model.
    pub model: Option<ModelDefinition>,
    /// The tools.
    pub tools: Vec<ToolDefinition>,
    /// How the instructions become a text.
    pub template: Option<Template>,
    /// The instructions for the model.
    pub instructions: Option<String>,
    /// More instructions, after the first ones.
    pub additional_instructions: Option<String>,
}

/// An offer of an agent with all that it needs.
#[derive(Clone, PartialEq, Default)]
pub struct AgentManifest {
    /// The name.
    pub name: Option<String>,
    /// The name for a person.
    pub display_name: Option<String>,
    /// What the agent does.
    pub description: Option<String>,
    /// Data of the author.
    pub metadata: Record,
    /// The agent.
    pub template: AgentDefinition,
    /// The values that a person gives before the first use.
    pub parameters: PropertySchema,
    /// What the agent needs.
    pub resources: Vec<Resource>,
}

/// Something that an agent needs.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Resource {
    /// The name in the manifest.
    pub name: Option<String>,
    /// The kind with its fields.
    pub kind: ResourceKind,
}

/// The kinds of resources.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub enum ResourceKind {
    /// A model.
    Model {
        /// The name of the model.
        id: Option<String>,
    },
    /// A tool.
    Tool {
        /// The name of the tool.
        id: Option<String>,
        /// Options of the tool.
        options: Record,
    },
    /// Another kind.
    Other(String),
}

impl AgentDefinition {
    /// True for an agent with a model and instructions. Only from such a definition the program can make an agent.
    #[must_use]
    pub fn is_prompt(&self) -> bool {
        let kind = self.kind.as_deref().map(plain);
        matches!(kind.as_deref(), Some("prompt" | "agent"))
    }
}

impl Default for ResourceKind {
    fn default() -> Self {
        Self::Other(String::new())
    }
}

impl ResourceKind {
    /// The kind as a word.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Model { .. } => "model",
            Self::Tool { .. } => "tool",
            Self::Other(kind) => kind,
        }
    }
}

impl std::fmt::Debug for ResourceKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

show_only!(AgentDefinition: kind name model tools);
show_only!(AgentManifest: name template resources);
from_value!(AgentDefinition AgentManifest Resource);

impl Part for AgentDefinition {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let agent = Self {
            kind: fields.text("kind")?,
            name: fields.name()?,
            display_name: fields.text("displayName")?,
            description: fields.text("description")?,
            metadata: fields.record("metadata")?,
            input_schema: fields.part("inputSchema")?,
            output_schema: fields.part("outputSchema")?,
            model: fields.part("model")?,
            tools: fields.parts("tools")?,
            template: fields.part("template")?,
            instructions: fields.text("instructions")?,
            additional_instructions: fields.text("additionalInstructions")?,
        };
        fields.finish();
        Ok(agent)
    }
}

impl Part for AgentManifest {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let manifest = Self {
            name: fields.name()?,
            display_name: fields.text("displayName")?,
            description: fields.text("description")?,
            metadata: fields.record("metadata")?.unwrap_or_default(),
            template: fields.part("template")?.unwrap_or_default(),
            parameters: fields.part("parameters")?.unwrap_or_default(),
            resources: fields.parts("resources")?,
        };
        fields.get("kind");
        fields.finish();
        Ok(manifest)
    }
}

impl ResourceKind {
    fn read(fields: &Fields<'_>) -> Result<Self> {
        Ok(match fields.kind().as_str() {
            "model" => Self::Model {
                id: fields.text("id")?,
            },
            "tool" => Self::Tool {
                id: fields.text("id")?,
                options: fields.record("options")?.unwrap_or_default(),
            },
            _ => Self::Other(fields.text("kind")?.unwrap_or_default()),
        })
    }
}

impl Part for Resource {
    fn read(source: Source<'_>) -> Result<Self> {
        let fields = source.fields()?;
        let resource = Self {
            name: fields.name()?,
            kind: ResourceKind::read(&fields)?,
        };
        fields.finish();
        Ok(resource)
    }
}
