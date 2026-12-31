//! The definition of an agent that a project keeps.
//!
//! [`to_prompt_agent`] makes one from an agent of this program, and [`FoundryProject::publish_agent`](crate::FoundryProject::publish_agent)
//! gives it to the project.

mod convert;
mod service;

use std::fmt;

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

pub use convert::to_prompt_agent;
pub use service::{AgentNotes, AgentVersion};

use crate::project::wrong;

const KIND: &str = "kind";
const PROMPT: &str = "prompt";

/// What a project knows about an agent: its model, its instructions, its tools and more.
///
/// It is the JSON of the service, so a field that this crate does not know stays in it.
#[derive(Clone, PartialEq)]
pub struct FoundryAgentDefinition(JsonMap);

impl FoundryAgentDefinition {
    /// Reads the JSON of the service.
    ///
    /// # Errors
    ///
    /// The field `kind` is missing.
    pub fn from_json(json: JsonMap) -> Result<Self> {
        let kind = json.get(KIND).and_then(Value::as_str);
        if kind.is_none_or(str::is_empty) {
            return Err(wrong("The definition of an agent has no 'kind'."));
        }
        Ok(Self(json))
    }

    /// The JSON for the service.
    #[must_use]
    pub fn to_json(&self) -> &JsonMap {
        &self.0
    }

    /// The kind of the agent. `prompt` is a model with instructions and tools.
    #[must_use]
    pub fn kind(&self) -> &str {
        self.text(KIND).unwrap_or_default()
    }

    /// The deployment of the model.
    #[must_use]
    pub fn model(&self) -> Option<&str> {
        self.text("model")
    }

    /// The instructions for the model.
    #[must_use]
    pub fn instructions(&self) -> Option<&str> {
        self.text("instructions")
    }

    /// The tools in their order, in the form of the service.
    #[must_use]
    pub fn tools(&self) -> &[Value] {
        let tools = self.0.get("tools").and_then(Value::as_array);
        tools.map_or(&[], Vec::as_slice)
    }

    /// Sets the inputs that a caller can fill in, by their name. An example of one is `{"description": "The city."}`.
    #[must_use]
    pub fn structured_inputs(self, inputs: JsonMap) -> Self {
        self.with("structured_inputs", inputs)
    }

    /// Sets the policy that filters content, by its name.
    #[must_use]
    pub fn rai_policy(self, name: impl Into<String>) -> Self {
        let config = JsonMap::from_iter([("rai_policy_name".to_owned(), name.into().into())]);
        self.with("rai_config", config)
    }

    /// Sets any other field of the service.
    #[must_use]
    pub fn with(mut self, field: impl Into<String>, value: impl Into<Value>) -> Self {
        self.0.insert(field.into(), value.into());
        self
    }

    fn text(&self, field: &str) -> Option<&str> {
        self.0.get(field)?.as_str()
    }
}

/// Instructions and tools can hold what nobody else may read, so only the kind, the model and the names of the fields are shown.
impl fmt::Debug for FoundryAgentDefinition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let fields: Vec<_> = self.0.keys().collect();
        f.debug_struct("FoundryAgentDefinition")
            .field("kind", &self.kind())
            .field("model", &self.model())
            .field("fields", &fields)
            .finish()
    }
}
