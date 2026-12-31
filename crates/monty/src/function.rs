//! The tool `execute_code`.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorContent, JsonMap, Letters, spaced_json};
use agent_framework_core::{
    ArgumentError, BoxFuture, DescriptionFormat, StateId, Tool, ToolBody, ToolContext, ToolEffect,
    ToolError,
};
use agent_framework_tools::code_act::parts::needs_approval;
use agent_framework_tools::code_act::{CodeActApproval, EXECUTE_CODE};
use agent_framework_tools::sandbox::HostCalls;
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use super::bridge::{Outcome, run};
use super::capture::{CaptureLimits, MountStates};
use super::gate::Turns;
use super::output::Output;
use super::stubs::type_stubs;
use super::texts::describe;
use super::{
    FileMount, MontyCodeActProvider, MontyError, MontyOptions, MontyRuntime, Program,
    ResourceLimits,
};

/// Runs code with the options that stay the same for ever.
pub(super) struct Executor {
    pub(super) runtime: Arc<dyn MontyRuntime>,
    pub(super) additional_properties: JsonMap,
    pub(super) approval: CodeActApproval,
    pub(super) workspace: Option<FileMount>,
    pub(super) limits: ResourceLimits,
    pub(super) max_tool_calls: u32,
    pub(super) max_output_letters: usize,
    pub(super) max_value_letters: usize,
    pub(super) capture: CaptureLimits,
    pub(super) format: DescriptionFormat,
    pub(super) detailed_errors: bool,
    pub(super) turns: Turns,
}

impl fmt::Debug for Executor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Executor")
            .field("approval", &self.approval)
            .field("workspace", &self.workspace)
            .field("limits", &self.limits)
            .field("detailed_errors", &self.detailed_errors)
            .finish_non_exhaustive()
    }
}

impl Executor {
    /// The tool with exactly these tools and mounts. Later changes of the provider do not reach it.
    pub(super) fn tool(self: &Arc<Self>, tools: Arc<[Tool]>, mounts: Arc<[FileMount]>) -> Tool {
        let schema = json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Python code to execute in a Monty interpreter.",
                },
            },
            "required": ["code"],
        });
        let needs_approval = needs_approval(self.approval, &tools);
        let description = describe(&tools, &mounts, &self.format);
        let body = Body {
            executor: Arc::clone(self),
            tools,
            mounts,
        };
        let tool = Tool::from_body(EXECUTE_CODE, description, schema, body);
        let tool = tool.with_effect(ToolEffect::Changes).change(|spec| {
            spec.additional_properties
                .clone_from(&self.additional_properties);
        });
        if needs_approval {
            tool.needs_approval()
        } else {
            tool
        }
    }

    /// The answer for a failure. The usual one says only what cannot hold data of the program.
    fn failure(&self, error: &MontyError) -> Vec<Content> {
        // The reason can hold data of the program, so the log does not have it.
        if matches!(error, MontyError::Unavailable(_)) {
            tracing::error!("Monty is not available, so the code did not run");
        }
        let details = if self.detailed_errors {
            Some(error.to_string())
        } else {
            error.public_text()
        };
        vec![
            ErrorContent {
                message: Some("Execution error".to_owned()),
                error_details: details,
                ..ErrorContent::default()
            }
            .into(),
        ]
    }
}

struct Body {
    executor: Arc<Executor>,
    tools: Arc<[Tool]>,
    mounts: Arc<[FileMount]>,
}

impl Body {
    async fn execute(
        &self,
        code: &str,
        mut context: ToolContext,
    ) -> Result<Vec<Content>, ToolError> {
        let executor = &self.executor;
        // It lives until the written files are read.
        let turn = if self.mounts.iter().any(FileMount::is_writable) {
            match executor.turns.wait(&context.values).await {
                Ok(turn) => Some(turn),
                Err(error) => return Ok(executor.failure(&error)),
            }
        } else {
            None
        };
        if let Some(turn) = &turn {
            turn.enter(&mut context.values);
        }
        let limits = executor.capture;
        let mounts = Arc::clone(&self.mounts);
        let before = spawn_blocking(move || MountStates::take(&mounts, &limits)).await?;
        let program = Program {
            script_name: "codeact.py",
            code: code.to_owned(),
            type_stubs: (!self.tools.is_empty()).then(|| type_stubs(&self.tools)),
            limits: executor.limits.clone(),
            mounts: Arc::clone(&self.mounts),
            output: Output::new(executor.max_output_letters),
        };
        let calls = HostCalls::new(
            Arc::clone(&self.tools),
            context,
            executor.detailed_errors,
            executor.max_tool_calls,
        );
        let outcome = match Box::pin(run(executor.runtime.as_ref(), program, &calls)).await? {
            Ok(outcome) => outcome,
            Err(error) => return Ok(executor.failure(&error)),
        };
        let mounts = Arc::clone(&self.mounts);
        let written = spawn_blocking(move || before.written(&mounts, &limits)).await?;
        let mut contents = contents(&outcome, executor.max_value_letters);
        contents.extend(written);
        Ok(contents)
    }
}

impl ToolBody for Body {
    /// The code can call each of its tools.
    fn state_ids(&self) -> Vec<StateId> {
        self.tools.iter().flat_map(Tool::state_ids).collect()
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let code = arguments.get("code").and_then(Value::as_str);
            let Some(code) = code.filter(|code| !code.trim().is_empty()) else {
                let text = "Code must be a non-empty string.";
                return Err(ArgumentError::new("code", "must not be empty", text).into());
            };
            let stop = context.stop.clone();
            tokio::select! {
                biased;
                _ = stop.stopped() => Err(ToolError::message("the run was stopped")),
                result = self.execute(code, context) => result,
            }
        })
    }
}

/// The contents for the model: the printed text, and the value of the last line as JSON with at most this many letters.
#[must_use]
pub fn contents(outcome: &Outcome, value_letters: usize) -> Vec<Content> {
    let mut contents = Vec::new();
    let mut printed = outcome.printed.replace("\r\n", "\n");
    if outcome.is_cut {
        if !printed.is_empty() {
            printed.push_str("\n\n");
        }
        printed.push_str("[stdout truncated]");
    }
    if !printed.is_empty() {
        contents.push(Content::text(printed));
    }
    if !outcome.value.is_null() {
        let mut value = spaced_json(&outcome.value, Letters::Unicode, false);
        if let Some((end, _)) = value.char_indices().nth(value_letters) {
            value.truncate(end);
            value.push_str("\n\n[value truncated]");
        }
        contents.push(Content::text(value));
    }
    if contents.is_empty() {
        let text = "Code executed successfully without output.";
        contents.push(Content::text(text));
    }
    contents
}

/// The tool without a provider. It keeps the tools and the mounts of these options for ever.
///
/// # Errors
///
/// The workspace is no folder.
pub fn execute_code(
    runtime: Arc<dyn MontyRuntime>,
    options: MontyOptions,
) -> Result<Tool, MontyError> {
    Ok(MontyCodeActProvider::new(runtime, options)?.tool())
}
