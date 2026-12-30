//! The context of one tool call.

use agent_framework_types::{Content, JsonMap};

use super::Stage;
use crate::{Tool, ToolContext, ToolError, Values};

/// One tool call, as tool middleware sees it.
#[derive(Debug)]
pub struct ToolCall {
    tool: Tool,
    is_approved: bool,
    /// The arguments. The check of the schema comes after all middleware, so a middleware can repair them. When a person approved
    /// the call, a change of the arguments needs a new approval.
    pub arguments: JsonMap,
    /// The result. It is empty before `next.run(..)`. Set it without `next` to answer without the tool.
    pub output: Option<Vec<Content>>,
    /// What the tool can know and do besides its arguments.
    pub context: ToolContext,
    /// Data that the tool middleware of this call share.
    pub metadata: Values,
}

impl Stage for ToolCall {
    type Halt = ToolError;
}

impl ToolCall {
    /// Starts the context of a call.
    #[must_use]
    pub fn new(tool: Tool, arguments: JsonMap, context: ToolContext) -> Self {
        Self {
            tool,
            is_approved: false,
            arguments,
            output: None,
            context,
            metadata: Values::new(),
        }
    }

    /// Says that a person approved exactly this call.
    #[must_use]
    pub fn approved(mut self) -> Self {
        self.is_approved = true;
        self
    }

    /// The tool.
    #[must_use]
    pub fn tool(&self) -> &Tool {
        &self.tool
    }

    /// True when a person, or a rule of a person, approved exactly this call.
    #[must_use]
    pub fn is_approved(&self) -> bool {
        self.is_approved
    }
}
