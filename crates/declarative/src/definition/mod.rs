//! What a definition of an agent says, as plain data.
//!
//! Reading a definition has no effect: it makes no client and calls nothing. [`AgentFactory`](crate::AgentFactory) makes the agent.

mod agent;
mod allowed;
mod connection;
mod dispatch;
mod model;
mod place;
mod reader;
mod schema;
mod template;
mod tool;

pub use agent::{AgentDefinition, AgentManifest, Resource, ResourceKind};
pub use allowed::AllowedValues;
pub use connection::{ConnectionDefinition, ConnectionKind};
pub use dispatch::Definition;
pub use model::{ModelDefinition, ModelOptions};
pub use schema::{Property, PropertySchema};
pub use template::{EnvironmentVariable, Format, Parser, ProtocolVersion, Template};
pub use tool::{ApprovalMode, Binding, FileSearch, McpServerDefinition, ToolDefinition, ToolKind};

use place::Place;
pub(crate) use reader::plain;

/// A definition can hold a key or a value of the environment in any text, so `Debug` shows only which part it is.
macro_rules! show_only {
    ($type:ident: $($field:ident)*) => {
        impl std::fmt::Debug for $type {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($type))
                    $(.field(stringify!($field), &self.$field))*
                    .finish_non_exhaustive()
            }
        }
    };
}
use show_only;

/// `from_value` of a part of a definition.
macro_rules! from_value {
    ($($type:ident)*) => {$(
        impl $type {
            /// Reads this part from the values of a definition.
            ///
            /// # Errors
            ///
            /// A field has a value that does not fit. The error names the place.
            pub fn from_value(
                value: &crate::Value,
                allowed: &crate::AllowedValues,
            ) -> agent_framework_core::types::Result<Self> {
                $crate::definition::reader::read(value, allowed)
            }
        }
    )*};
}
use from_value;
