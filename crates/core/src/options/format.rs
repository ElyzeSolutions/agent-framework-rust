//! The form of the answer.

use std::sync::Arc;

use agent_framework_types::JsonMap;
use serde_json::Value;

/// The form of the answer.
#[derive(Debug, Clone, PartialEq)]
pub enum ResponseFormat {
    /// Normal text.
    Text,
    /// Any JSON object.
    JsonObject,
    /// JSON that follows a schema.
    JsonSchema(JsonSchemaFormat),
    /// The form that one service knows. It goes into the request as it is.
    Other(JsonMap),
}

/// A schema for the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonSchemaFormat {
    /// The name for the service.
    pub name: String,
    /// The JSON schema.
    pub schema: Arc<Value>,
    /// The service follows the schema exactly.
    pub strict: bool,
    /// What the answer is for.
    pub description: Option<String>,
}

impl ResponseFormat {
    /// The schema of a Rust type. Read the answer with [`AgentResponse::parse`](crate::types::AgentResponse::parse).
    #[cfg(feature = "schema")]
    #[must_use]
    pub fn of<T: schemars::JsonSchema>() -> Self {
        Self::schema(T::schema_name(), crate::schema_of::<T>())
    }

    /// A schema with a name. The service follows it exactly.
    pub fn schema(name: impl Into<String>, schema: Value) -> Self {
        Self::JsonSchema(JsonSchemaFormat {
            name: name.into(),
            schema: Arc::new(crate::canonical_schema(schema)),
            strict: true,
            description: None,
        })
    }
}
