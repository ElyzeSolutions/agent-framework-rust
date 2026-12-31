//! The tool `execute_code`.

use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::{Content, JsonMap};
use agent_framework_core::{
    ArgumentError, BoxFuture, StateId, Tool, ToolBody, ToolContext, ToolEffect, ToolError,
    join_tools,
};
use serde_json::json;
use tokio::task::spawn_blocking;

use super::bridge::{Run, Runner};
use super::message::CodeResult;
use super::mounts::MountSnapshot;
use super::python::{Script, check_python, code_variables};
use super::texts::describe;
use super::{CodeActApproval, CodeActError, CodeActOptions, CodeValidator, FileMount};
use crate::shell::parts::ThisHost;

/// The name of the tool.
pub const EXECUTE_CODE: &str = "execute_code";

/// Runs code with the options that the program chose at the start.
pub(super) struct Executor {
    runner: Runner,
    validator: Option<CodeValidator>,
    approval: CodeActApproval,
}

impl Executor {
    /// Checks the path of Python. It takes everything but the tools and the mounts, because these can change.
    pub(super) fn new(python: PathBuf, options: &CodeActOptions) -> Result<Self, CodeActError> {
        check_python(&python, &ThisHost)?;
        let time = options.limits.validation_timeout;
        let validator = options.validation.clone();
        let validator = validator.map(|options| CodeValidator::new(python.clone(), time, options));
        let script = options.runner_script.clone();
        let runner = Runner {
            python,
            script: script.map_or(Script::RUNNER, Script::File),
            limits: options.limits,
            variables: code_variables(&options.environment, &ThisHost),
            workdir: options.working_directory.clone(),
            detailed_errors: options.detailed_errors,
        };
        Ok(Self {
            runner,
            validator,
            approval: options.approval,
        })
    }

    /// The tool with exactly these tools and mounts. Later changes of the provider do not reach it.
    pub(super) fn tool(self: &Arc<Self>, tools: Vec<Tool>, mounts: Vec<FileMount>) -> Tool {
        let schema = json!({
            "type": "object",
            "properties": {
                "code": {
                    "type": "string",
                    "description": "Python source code to execute locally in the agent environment.",
                },
            },
            "required": ["code"],
        });
        let needs_approval = needs_approval(self.approval, &tools);
        let description = describe(&tools, &mounts);
        let body = Body {
            executor: Arc::clone(self),
            tools,
            mounts: mounts.into(),
        };
        let tool = Tool::from_body(EXECUTE_CODE, description, schema, body);
        let tool = tool.with_effect(ToolEffect::Changes);
        if needs_approval {
            tool.needs_approval()
        } else {
            tool
        }
    }
}

/// Whether a person must say yes before the code runs. The code calls its tools without a question, so one tool that needs it is enough.
#[must_use]
pub fn needs_approval(approval: CodeActApproval, tools: &[Tool]) -> bool {
    approval == CodeActApproval::Always || tools.iter().any(|tool| tool.spec().needs_approval)
}

struct Body {
    executor: Arc<Executor>,
    tools: Vec<Tool>,
    mounts: Arc<[FileMount]>,
}

impl Body {
    async fn execute(&self, code: &str, context: &ToolContext) -> Result<Vec<Content>, ToolError> {
        if let Some(validator) = &self.executor.validator {
            validator.validate(code).await?;
        }
        let mounts = Arc::clone(&self.mounts);
        let before = spawn_blocking(move || MountSnapshot::take(&mounts)).await?;
        let run = Run {
            runner: &self.executor.runner,
            tools: &self.tools,
            context,
        };
        let result = Box::pin(run.run(code)).await?;
        let mounts = Arc::clone(&self.mounts);
        let limits = self.executor.runner.limits;
        let written = spawn_blocking(move || before.written(&mounts, &limits)).await?;
        Ok(contents(result, written))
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
            let code = arguments.get("code").and_then(|code| code.as_str());
            let code = code.filter(|code| !code.trim().is_empty());
            let Some(code) = code else {
                let text = "Parameter 'code' must not be empty.";
                return Err(ArgumentError::new("code", "must not be empty", text).into());
            };
            tokio::select! {
                biased;
                _ = context.stop.stopped() => Err(ToolError::message("the run was stopped")),
                result = self.execute(code, &context) => result,
            }
        })
    }
}

/// The contents for the model: the outputs, the value of the last line, and the written files.
#[must_use]
pub fn contents(result: CodeResult, written: Vec<Content>) -> Vec<Content> {
    let mut contents = Vec::new();
    let output = |mut text: String, is_cut: bool, note: &str| {
        if is_cut {
            text.push_str(note);
        }
        text
    };
    if !result.stdout.is_empty() {
        let text = output(
            result.stdout,
            result.stdout_truncated,
            "\n[stdout truncated]",
        );
        contents.push(Content::text(text));
    }
    if !result.stderr.is_empty() {
        let text = output(
            result.stderr,
            result.stderr_truncated,
            "\n[stderr truncated]",
        );
        contents.push(Content::text(format!("stderr:\n{text}")));
    }
    if let Some(value) = result.output {
        contents.push(Content::text(format!("result:\n{value}")));
    }
    contents.extend(written);
    if contents.is_empty() {
        let text = "Code executed successfully without output.";
        contents.push(Content::text(text));
    }
    contents
}

/// The tool for local Python code without a provider. It keeps the tools and the mounts of these options for ever.
///
/// The code runs with all the rights of this program. The check before the run stops the usual mistakes and no attack, so use it inside of
/// a container or another sandbox.
///
/// # Errors
///
/// `python` is no full path of a file, a mount does not exist, or two tools have the same name.
pub fn code_function(
    python: impl Into<PathBuf>,
    options: CodeActOptions,
) -> Result<Tool, CodeActError> {
    let executor = Arc::new(Executor::new(python.into(), &options)?);
    let mut tools = Vec::new();
    join_tools(&mut tools, &options.tools)
        .map_err(|error| CodeActError::Options(error.to_string()))?;
    let mounts = options.file_mounts.into_iter();
    let mounts = mounts.map(|mount| mount.normalized());
    Ok(executor.tool(tools, mounts.collect::<Result<_, _>>()?))
}
