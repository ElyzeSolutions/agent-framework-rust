//! Agents and workflows from YAML for Agent Framework.
//!
//! A definition is input from outside. It names a client, a tool or a value, and the program decides what stands behind the name. So a
//! definition never starts a program, never reads a file, and never sees a variable of the environment that the program did not allow.

mod definition;
mod factory;
mod formula;
mod state;
mod value;
mod yaml;

pub use definition::{
    AgentDefinition, AgentManifest, AllowedValues, ApprovalMode, Binding, ConnectionDefinition,
    ConnectionKind, Definition, EnvironmentVariable, FileSearch, Format, McpServer,
    ModelDefinition, ModelOptions, Parser, Property, PropertySchema, ProtocolVersion, Resource,
    ResourceKind, Template, ToolDefinition, ToolKind,
};
pub use factory::{AgentFactory, ClientRequest};
pub use formula::{Formula, FormulaError, FormulaErrorKind};
pub use state::{StateLimits, WorkflowState};
pub use value::{Number, Record, Value};
pub use yaml::from_yaml;
