//! A tool call that somebody expects.

use agent_framework_core::types::JsonMap;

/// A tool call that an agent should make. The evaluator decides what must fit: the order, more calls, the arguments.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ExpectedToolCall {
    /// The name of the tool.
    pub name: String,
    /// The arguments. `None`: nobody checks them.
    pub arguments: Option<JsonMap>,
}

impl ExpectedToolCall {
    /// A call of this tool with any arguments.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            arguments: None,
        }
    }

    /// Sets the arguments that the call should have.
    #[must_use]
    pub fn with_arguments(mut self, arguments: JsonMap) -> Self {
        self.arguments = Some(arguments);
        self
    }
}
