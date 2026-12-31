//! Tools that call an HTTP API or catch a result in a fixed form.

use agent_framework_core::Tool;
use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

use super::{Fields, connection};

/// How the service signs in to an API.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub enum OpenApiLogin {
    /// The API is open for everybody.
    #[default]
    Anonymous,
    /// A connection of the project has the login. The value is its id.
    Connection(String),
    /// The managed identity of the project asks for a token for this audience.
    ManagedIdentity(String),
}

impl OpenApiLogin {
    fn json(self) -> Value {
        match self {
            Self::Anonymous => json!({"type": "anonymous"}),
            Self::Connection(id) => {
                json!({"type": "project_connection", "security_scheme": connection(id)})
            }
            Self::ManagedIdentity(audience) => {
                json!({"type": "managed_identity", "security_scheme": {"audience": audience}})
            }
        }
    }
}

/// Calls an HTTP API that an `OpenAPI` document describes. Foundry sends the requests, not your program.
#[derive(Debug, Clone, Default)]
pub struct OpenApi {
    /// The name of the API for the model.
    pub name: String,
    /// What the API is good for.
    pub description: Option<String>,
    /// The `OpenAPI` document.
    pub spec: JsonMap,
    /// How Foundry signs in to the API.
    pub login: OpenApiLogin,
    /// Names of parameters that the service fills in itself.
    pub default_params: Vec<String>,
    /// More settings.
    pub more: JsonMap,
}

impl From<OpenApi> for Tool {
    fn from(tool: OpenApi) -> Self {
        let params = tool.default_params;
        Fields::new(tool.more)
            .with("name", tool.name)
            .text("description", tool.description)
            .with("spec", tool.spec)
            .with("auth", tool.login.json())
            .maybe("default_params", (!params.is_empty()).then_some(params))
            .nested("openapi")
    }
}

/// Catches a result of the agent in a fixed form, beside its answer.
#[derive(Debug, Clone, Default)]
pub struct StructuredOutput {
    /// The name of the result.
    pub name: String,
    /// What the model writes there.
    pub description: String,
    /// The JSON schema of the result.
    pub schema: JsonMap,
    /// The model must follow the schema exactly.
    pub strict: bool,
    /// More settings of the tool.
    pub more: JsonMap,
}

impl From<StructuredOutput> for Tool {
    fn from(tool: StructuredOutput) -> Self {
        let output = Fields::new(JsonMap::new())
            .with("name", tool.name)
            .with("description", tool.description)
            .with("schema", tool.schema)
            .with("strict", tool.strict);
        Fields::new(tool.more)
            .with("outputs", output.0)
            .tool("capture_structured_outputs")
    }
}
