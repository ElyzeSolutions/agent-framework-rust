//! The calls of tools that come out of a sandbox.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::JsonMap;
use agent_framework_core::{ResultProperties, Tool, ToolContext, ToolError};
use serde_json::Value;

/// Why a call failed, as the code sees it: an exception with a type and a text.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostFailure {
    /// The name of the exception in Python.
    pub kind: String,
    /// The text.
    pub message: String,
}

impl HostFailure {
    /// A failure.
    pub fn new(kind: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
        }
    }
}

/// Calls the tools for one run of the code. A copy belongs to the same run.
#[derive(Debug, Clone)]
pub struct HostCalls {
    tools: Arc<[Tool]>,
    context: ToolContext,
    detailed_errors: bool,
    most: u32,
    made: Arc<AtomicU32>,
}

impl HostCalls {
    /// The code can make `most` calls. `context` is the one of the tool that runs the code.
    #[must_use]
    pub fn new(tools: Arc<[Tool]>, context: ToolContext, detailed_errors: bool, most: u32) -> Self {
        Self {
            tools,
            context,
            detailed_errors,
            most,
            made: Arc::default(),
        }
    }

    /// The tool with this name.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name() == name)
    }

    /// Calls a tool. The inner answer is for the code.
    ///
    /// # Errors
    ///
    /// The tool wants to stop the whole run.
    pub async fn call(
        &self,
        name: &str,
        arguments: JsonMap,
    ) -> Result<Result<Value, HostFailure>, ToolError> {
        let Some(tool) = self.find(name) else {
            return Ok(Err(self.unknown(name)));
        };
        let next = |made: u32| (made < self.most).then_some(made + 1);
        let made = (self.made).try_update(Ordering::AcqRel, Ordering::Acquire, next);
        let Ok(made) = made else {
            let text = format!(
                "The code has made {} calls of tools, and more are not allowed.",
                self.most
            );
            return Ok(Err(HostFailure::new("RuntimeError", text)));
        };
        let context = ToolContext {
            id: format!("{}/{}", self.context.id, made + 1),
            result_properties: ResultProperties::default(),
            ..self.context.clone()
        };
        match tool.invoke_raw(arguments, context).await {
            Ok(value) => Ok(Ok(value)),
            Err(error) => host_failure(error, self.detailed_errors).map(Err),
        }
    }

    /// The answer for a name that no tool has.
    #[must_use]
    pub fn unknown(&self, name: &str) -> HostFailure {
        let mut names: Vec<_> = self.tools.iter().map(Tool::name).collect();
        names.sort_unstable();
        let names = if names.is_empty() {
            "<none>".to_owned()
        } else {
            names.join(", ")
        };
        let text = format!("Tool '{name}' is not registered. Available tools: {names}");
        HostFailure::new("ValueError", text)
    }
}

/// The failure of a tool for the code that called it. Without details, the code learns only that the tool failed, because the text can hold
/// data of the program.
///
/// # Errors
///
/// The error must stop the whole run.
pub(crate) fn host_failure(error: ToolError, is_detailed: bool) -> Result<HostFailure, ToolError> {
    match error {
        ToolError::Abort(_) => Err(error),
        error if is_detailed => Ok(describe(&error)),
        // This text names the place and the rule, and no value. With it the code can do better.
        ToolError::InvalidArguments(error) => Ok(HostFailure::new("ValueError", error.to_string())),
        _ => {
            let text = "Host tool execution failed.";
            Ok(HostFailure::new("RuntimeError", text))
        }
    }
}

/// The kind and the text of a failure, with all its causes.
fn describe(error: &ToolError) -> HostFailure {
    match error {
        ToolError::Failed(error) | ToolError::Abort(error) => {
            let mut texts = vec![error.to_string()];
            let mut cause = std::error::Error::source(error);
            while let Some(error) = cause {
                let text = error.to_string();
                // Some errors have the text of their cause.
                if texts.last().is_none_or(|last| !last.contains(&text)) {
                    texts.push(text);
                }
                cause = error.source();
            }
            HostFailure::new(format!("{:?}", error.kind()), texts.join(": "))
        }
        ToolError::InvalidArguments(error) => HostFailure::new("ValueError", &error.detail),
        ToolError::Refused(text) => HostFailure::new("Refused", text),
        _ => {
            let text =
                "the tool needs a person or wants to end the run, and code cannot wait for that";
            HostFailure::new("RuntimeError", text)
        }
    }
}
