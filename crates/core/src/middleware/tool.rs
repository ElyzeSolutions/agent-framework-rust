//! The context of one tool call.

use std::fmt;
use std::sync::Arc;

use agent_framework_types::{Content, JsonMap};

use super::Stage;
use crate::{Tool, ToolContext, ToolError, Values};

/// Makes the arguments that only the tool may see.
///
/// Arguments can stand for contents that nobody else may read. Then [`ToolCall::arguments`] has only the references, so no
/// middleware, no log and no request to a person shows a content.
pub trait HiddenArguments: Send + Sync {
    /// Gives the real arguments directly before the tool runs. They must fit the schema, see [`Tool::check_arguments`]. The
    /// context is a copy for this one run of the tool.
    ///
    /// # Errors
    ///
    /// The tool must not run. An error must not show a part of a hidden content.
    fn open(&self, call: &ToolCall, context: &mut ToolContext) -> Result<JsonMap, ToolError>;
}

impl fmt::Debug for dyn HiddenArguments {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HiddenArguments")
    }
}

/// One tool call, as tool middleware sees it.
#[derive(Debug)]
pub struct ToolCall {
    tool: Tool,
    is_approved: bool,
    is_for_host: bool,
    request_id: Option<String>,
    /// The arguments. The check of the schema comes after all middleware, so a middleware can repair them. When a person approved
    /// the call, a change of the arguments needs a new approval.
    pub arguments: JsonMap,
    /// The result. It is empty before `next.run(..)`. Set it without `next` to answer without the tool.
    pub output: Option<Vec<Content>>,
    /// What the tool can know and do besides its arguments.
    pub context: ToolContext,
    /// Data that the tool middleware of this call share.
    pub metadata: Values,
    /// Replaces the arguments for the tool alone.
    pub hidden: Option<Arc<dyn HiddenArguments>>,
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
            is_for_host: false,
            request_id: None,
            arguments,
            output: None,
            context,
            metadata: Values::new(),
            hidden: None,
        }
    }

    /// Says that a person approved exactly this call.
    #[must_use]
    pub fn approved(mut self) -> Self {
        self.is_approved = true;
        self
    }

    /// Names the request that the person answered.
    #[must_use]
    pub fn answers(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    /// Says that the caller runs this call, and not the loop. Only a gate sees such a call.
    #[must_use]
    pub fn for_host(mut self) -> Self {
        self.is_for_host = true;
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

    /// True when the caller runs this call. No middleware is around it.
    #[must_use]
    pub fn is_for_host(&self) -> bool {
        self.is_for_host
    }

    /// The id of the request that a person answered with yes. It comes from the record of the session and not from the answer, so
    /// it says which question the person saw. A rule that approves many calls has no id here.
    #[must_use]
    pub fn request_id(&self) -> Option<&str> {
        self.request_id.as_deref()
    }

    /// Checks the arguments and runs the tool, as the innermost step of the chain. `checked` has arguments that fit already.
    ///
    /// # Errors
    ///
    /// The arguments do not fit, or the tool failed.
    pub async fn run_tool(&mut self, checked: Option<&JsonMap>) -> Result<(), ToolError> {
        let mut context = self.context.clone();
        let arguments = if let Some(hidden) = &self.hidden {
            hidden.open(self, &mut context)?
        } else {
            if checked != Some(&self.arguments) {
                self.arguments = self.tool.check_arguments(self.arguments.clone())?;
            }
            self.arguments.clone()
        };
        let shown = self.hidden.as_ref().map(|_| &self.arguments);
        self.output = Some(self.tool.run_for(arguments, shown, context).await?);
        Ok(())
    }
}
