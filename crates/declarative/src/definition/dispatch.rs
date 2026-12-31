//! Finds out what a definition is.

use agent_framework_core::types::Result;

use super::reader::{plain, read};
use super::{
    AgentDefinition, AgentManifest, AllowedValues, ApprovalMode, Binding, ConnectionDefinition,
    EnvironmentVariable, Format, ModelOptions, Parser, Property, PropertySchema, ProtocolVersion,
    Resource, Template, ToolDefinition,
};
use crate::value::Value;

/// Any part of a definition that can be alone in a file.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Definition {
    /// An offer of an agent. It is what a definition without a kind is.
    Manifest(Box<AgentManifest>),
    /// An agent.
    Agent(Box<AgentDefinition>),
    /// Something that an agent needs.
    Resource(Resource),
    /// A tool.
    Tool(Box<ToolDefinition>),
    /// A connection.
    Connection(Box<ConnectionDefinition>),
    /// A value of a schema.
    Property(Box<Property>),
    /// A schema.
    Schema(PropertySchema),
    /// Which calls of an MCP server need a yes.
    Approval(ApprovalMode),
    /// A name for a tool.
    Binding(Binding),
    /// The language of a template.
    Format(Format),
    /// What reads the text of a template.
    Parser(Parser),
    /// A template.
    Template(Template),
    /// The options of a model.
    ModelOptions(Box<ModelOptions>),
    /// The version of a protocol.
    ProtocolVersion(ProtocolVersion),
    /// A variable.
    EnvironmentVariable(EnvironmentVariable),
}

impl Definition {
    /// Reads a definition by its `kind`. A kind that is not known gives nothing.
    ///
    /// # Errors
    ///
    /// The value is no map, or a field has a value that does not fit. The error names the place.
    pub fn from_value(value: &Value, allowed: &AllowedValues) -> Result<Option<Self>> {
        let Some(kind) = value.get("kind").filter(|kind| !kind.is_blank()) else {
            return Ok(Some(Self::Manifest(read(value, allowed)?)));
        };
        Ok(Some(
            match plain(kind.as_text().unwrap_or_default()).as_str() {
                "prompt" | "agent" => Self::Agent(read(value, allowed)?),
                "tool" | "model" | "resource" => Self::Resource(read(value, allowed)?),
                "function" | "custom" | "websearch" | "filesearch" | "mcp" | "openapi"
                | "codeinterpreter" => Self::Tool(read(value, allowed)?),
                "reference" | "remote" | "key" | "apikey" | "anonymous" | "connection" => {
                    Self::Connection(read(value, allowed)?)
                }
                "array" | "object" | "property" => Self::Property(read(value, allowed)?),
                "always" | "never" | "specify" | "approvalmode" => {
                    Self::Approval(read(value, allowed)?)
                }
                "binding" => Self::Binding(read(value, allowed)?),
                "format" => Self::Format(read(value, allowed)?),
                "parser" => Self::Parser(read(value, allowed)?),
                "template" => Self::Template(read(value, allowed)?),
                "modeloptions" => Self::ModelOptions(read(value, allowed)?),
                "propertyschema" => Self::Schema(read(value, allowed)?),
                "protocolversion" => Self::ProtocolVersion(read(value, allowed)?),
                "environmentvariable" => Self::EnvironmentVariable(read(value, allowed)?),
                _ => return Ok(None),
            },
        ))
    }
}
