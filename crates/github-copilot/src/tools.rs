//! The tools of the framework as tools of GitHub Copilot. Copilot asks for a call, and the tool runs in this process.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, FunctionCall, JsonMap, Result,
};
use agent_framework_core::{Tool, ToolError, ToolRunner};
use async_trait::async_trait;
use copilot_sdk::tool::{ToolHandler, try_tool_parameters};
use copilot_sdk::{SessionId, ToolInvocation, ToolResult, ToolResultExpanded};
use futures_util::FutureExt;
use serde_json::Value;
use tracing::Instrument;
use uuid::Uuid;

use crate::desk::{Desk, Guard, Signal};
use crate::locks;

/// The tools of a run for the SDK.
///
/// # Errors
///
/// The arguments of a tool are not an object.
pub(crate) fn definitions(desk: &Arc<Desk>) -> Result<Vec<copilot_sdk::Tool>> {
    let runs_here = |tool: &&Tool| {
        let is_service = matches!(tool.runner(), ToolRunner::Service(_));
        if is_service {
            tracing::warn!(
                "GitHub Copilot does not have the service tool '{}'. It is left out.",
                tool.name()
            );
        }
        !is_service
    };
    let define = |tool: &Tool| {
        let spec = tool.spec();
        let parameters =
            try_tool_parameters(spec.parameters.as_ref().clone()).map_err(|error| {
                let text = format!("The arguments of tool '{}' must be an object.", spec.name);
                Error::new(ErrorKind::InvalidValue, text).with_source(error)
            })?;
        let mut definition = copilot_sdk::Tool::new(&spec.name)
            .with_description(&spec.description)
            .with_handler(Arc::new(OwnTool {
                tool: tool.clone(),
                desk: Arc::clone(desk),
            }));
        definition.parameters = parameters;
        Ok(definition)
    };
    desk.tools.iter().filter(runs_here).map(define).collect()
}

struct OwnTool {
    tool: Tool,
    desk: Arc<Desk>,
}

#[async_trait]
impl ToolHandler for OwnTool {
    async fn call(
        &self,
        invocation: ToolInvocation,
    ) -> std::result::Result<ToolResult, copilot_sdk::Error> {
        let desk = &self.desk;
        let _running = desk.start_tool();
        // The run ends when nobody reads it. Then its tools end too.
        let result = tokio::select! {
            biased;
            _ = desk.end.stopped() => failure("Error: The run ended.", "The run ended."),
            result = self.run(invocation).instrument(desk.span()) => result,
        };
        Ok(ToolResult::Expanded(result))
    }
}

fn failure(text: impl Into<String>, error: impl Into<String>) -> ToolResultExpanded {
    let mut result = ToolResultExpanded::new(text, "failure");
    result.error = Some(error.into());
    result
}

impl OwnTool {
    async fn run(&self, invocation: ToolInvocation) -> ToolResultExpanded {
        let name = self.tool.name();
        let session = invocation.session_id;
        let id = invocation.tool_call_id;
        let arguments = match invocation.arguments {
            Value::Object(arguments) => arguments,
            Value::Null => JsonMap::new(),
            _ => {
                let text = "The arguments must be an object.";
                return failure(format!("Error: {text}"), text);
            }
        };
        if self.tool.spec().needs_approval && !self.may_run(session, &id, &arguments).await {
            tracing::info!("Denying execution of tool '{name}' (approval_mode='always_require').");
            let text = format!(
                "Tool '{name}' requires human approval (approval_mode='always_require') and the request was denied."
            );
            return failure(text, "approval_denied");
        }
        let mut context = self.desk.context.clone();
        context.id = Uuid::new_v4().to_string();
        context.call_id = id;
        let held = self.desk.state().locks.clone();
        let work = locks::inside(held, self.tool.invoke(arguments, context));
        // A tool that panics is a tool that failed. The other calls and the run go on.
        let output = AssertUnwindSafe(work).catch_unwind().await;
        let output =
            output.unwrap_or_else(|_| Err(ToolError::message("The tool stopped in the middle.")));
        match output {
            Ok(contents) | Err(ToolError::EndRun(Some(contents))) => {
                ToolResultExpanded::new(self.plain(contents), "success")
            }
            Err(error) => {
                let text = self.problem(error);
                failure(format!("Error: {text}"), text)
            }
        }
    }

    async fn may_run(&self, session: SessionId, id: &str, arguments: &JsonMap) -> bool {
        let name = self.tool.name();
        let callback = match &self.desk.guard {
            // The functions of the caller had this call before.
            Guard::Caller => return true,
            Guard::Person => {
                // Copilot can start a call without a question. Then the function for permissions hears of it here.
                return self.desk.take_allowed(name, id, arguments)
                    || self.desk.ask_about(session, name, id, arguments).await;
            }
            Guard::Callback(callback) => callback,
        };
        let call = FunctionCall::new(
            format!("af-copilot-approval::{name}"),
            name,
            arguments.clone(),
        );
        let answer = AssertUnwindSafe(async { callback(call).await })
            .catch_unwind()
            .await;
        if !matches!(answer, Ok(Ok(_))) {
            tracing::error!(
                "on_function_approval callback raised for tool '{name}'; denying execution."
            );
        }
        matches!(answer, Ok(Ok(true)))
    }

    /// The texts of a result. Copilot gets nothing else from a tool of the framework.
    fn plain(&self, contents: Vec<Content>) -> String {
        let mut texts = Vec::new();
        let mut dropped = 0;
        for content in contents {
            match content.kind {
                ContentKind::Text(text) if !text.text.is_empty() => texts.push(text.text),
                ContentKind::Data(_) | ContentKind::Uri(_) => dropped += 1,
                _ => {}
            }
        }
        if dropped > 0 {
            // Safe in a log: `dropped` is a number.
            tracing::warn!(
                "GitHub Copilot does not support rich tool content; dropping {dropped} non-text item(s) from '{}'.",
                self.tool.name()
            );
        }
        texts.join("\n")
    }

    /// The text of an error for Copilot.
    fn problem(&self, error: ToolError) -> String {
        match error {
            ToolError::Failed(error) => error.message().to_owned(),
            ToolError::InvalidArguments(error) => {
                format!("{error} {}", error.detail).trim_end().to_owned()
            }
            ToolError::Refused(text) => text,
            ToolError::Abort(error) => {
                self.desk.tell(Signal::Abort(error));
                "The run ends.".to_owned()
            }
            ToolError::NeedsInput(_) => {
                "The tool needs a person, and GitHub Copilot cannot wait for one here.".to_owned()
            }
            _ => "The tool ended the run.".to_owned(),
        }
    }
}
