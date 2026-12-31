//! The tool `execute_code`.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::{Content, ErrorContent, JsonMap};
use agent_framework_core::{
    ArgumentError, BoxFuture, DescriptionFormat, StateId, Tool, ToolBody, ToolContext, ToolEffect,
    ToolError,
};
use agent_framework_tools::code_act::parts::needs_approval;
use agent_framework_tools::code_act::{CodeActApproval, EXECUTE_CODE};
use agent_framework_tools::sandbox::HostCalls;
use serde_json::{Value, json};
use tokio::task::spawn_blocking;

use super::input::Input;
use super::pool::Plan;
use super::texts::describe;
use super::worker::Report;
use super::{
    AllowedDomain, FileMount, HyperlightCodeActProvider, HyperlightError, HyperlightLimits,
    HyperlightOptions, Sandboxes,
};

/// Runs code with the options that stay the same for ever.
pub(super) struct Executor {
    pub(super) sandboxes: Sandboxes,
    pub(super) additional_properties: JsonMap,
    pub(super) approval: CodeActApproval,
    pub(super) workspace: Option<PathBuf>,
    pub(super) limits: HyperlightLimits,
    pub(super) format: DescriptionFormat,
    pub(super) detailed_errors: bool,
}

impl fmt::Debug for Executor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Executor")
            .field("sandboxes", &self.sandboxes)
            .field("approval", &self.approval)
            .field("workspace", &self.workspace)
            .field("limits", &self.limits)
            .field("detailed_errors", &self.detailed_errors)
            .finish_non_exhaustive()
    }
}

/// What the code of one tool can reach. Later changes of the provider do not change it.
#[derive(Debug, Clone)]
pub(super) struct Reach {
    pub(super) tools: Arc<[Tool]>,
    pub(super) mounts: Arc<[FileMount]>,
    /// In the order of their names.
    pub(super) domains: Vec<AllowedDomain>,
}

impl Executor {
    pub(super) fn tool(self: &Arc<Self>, reach: Reach) -> Tool {
        let schema = json!({
            "type": "object",
            "title": "_ExecuteCodeInput",
            "properties": {
                "code": {
                    "type": "string",
                    "title": "Code",
                    "description": "Python code to execute in an isolated Hyperlight sandbox.",
                },
            },
            "required": ["code"],
        });
        let needs_approval = needs_approval(self.approval, &reach.tools);
        let has_workspace = self.workspace.is_some();
        let description = describe(
            &reach.tools,
            has_workspace,
            &reach.mounts,
            &reach.domains,
            &self.format,
        );
        let body = Body {
            executor: Arc::clone(self),
            reach,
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
    fn failure(&self, error: &HyperlightError) -> Vec<Content> {
        // The reason can hold data of the program, so the log does not have it.
        match error {
            HyperlightError::Unavailable(_) => {
                tracing::error!("Hyperlight is not available, so the code did not run");
            }
            HyperlightError::Input(_) => {
                tracing::error!("the files for the code cannot be used, so it did not run");
            }
            _ => {}
        }
        let details = if self.detailed_errors {
            error.to_string()
        } else {
            error.public_text()
        };
        vec![failed(Some(details))]
    }
}

struct Body {
    executor: Arc<Executor>,
    reach: Reach,
}

impl Body {
    async fn execute(&self, code: &str, context: ToolContext) -> Result<Vec<Content>, ToolError> {
        let (executor, reach) = (&self.executor, &self.reach);
        let limits = &executor.limits;
        let input = {
            let (workspace, mounts) = (executor.workspace.clone(), Arc::clone(&reach.mounts));
            let most = limits.max_input_bytes;
            spawn_blocking(move || Input::scan(workspace.as_deref(), &mounts, most)).await?
        };
        let input = match input {
            Ok(input) => input,
            Err(error) => return Ok(executor.failure(&error)),
        };
        let mut tools: Vec<_> = reach
            .tools
            .iter()
            .map(|tool| tool.name().to_owned())
            .collect();
        tools.sort_unstable();
        let plan = Plan {
            tools,
            has_files: executor.workspace.is_some() || !reach.mounts.is_empty(),
            input,
            domains: reach.domains.clone(),
            limits: limits.sandbox.clone(),
        };
        let calls = HostCalls::new(
            Arc::clone(&reach.tools),
            context,
            executor.detailed_errors,
            limits.max_tool_calls,
        );
        let sandboxes = &executor.sandboxes;
        let run = sandboxes.run(Arc::new(plan), code, limits.execution_time, &calls);
        match Box::pin(run).await? {
            Ok(report) => Ok(contents(
                report,
                executor.detailed_errors,
                limits.max_printed_letters,
            )),
            Err(error) => Ok(executor.failure(&error)),
        }
    }
}

impl ToolBody for Body {
    /// The code can call each of its tools.
    fn state_ids(&self) -> Vec<StateId> {
        self.reach.tools.iter().flat_map(Tool::state_ids).collect()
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

fn failed(error_details: Option<String>) -> Content {
    ErrorContent {
        message: Some("Execution error".to_owned()),
        error_details,
        ..ErrorContent::default()
    }
    .into()
}

/// A printed text with at most this many letters. `None` when nothing was printed.
fn printed(text: &str, letters: usize, name: &str) -> Option<String> {
    let mut text = text.replace("\r\n", "\n");
    if let Some((end, _)) = text.char_indices().nth(letters) {
        text.truncate(end);
        text.push_str("\n\n[");
        text.push_str(name);
        text.push_str(" truncated]");
    }
    Some(text).filter(|text| !text.is_empty())
}

/// The contents for the model: the printed text, the files, and the printed errors. Each text has at most `letters` letters.
///
/// When the code failed, the model sees the printed errors only when `is_detailed`: they can hold data of the program.
#[must_use]
pub fn contents(report: Report, is_detailed: bool, letters: usize) -> Vec<Content> {
    let stdout = printed(&report.result.stdout, letters, "stdout");
    let stderr = printed(&report.result.stderr, letters, "stderr");
    let mut contents: Vec<Content> = stdout.map(Content::text).into_iter().collect();
    match report.files {
        Ok(files) => contents.extend(files),
        Err(problem) => {
            contents.push(failed(Some(problem)));
            return contents;
        }
    }
    if !report.result.is_success {
        let details = stderr.unwrap_or_else(|| "Unknown sandbox error".to_owned());
        contents.push(failed(is_detailed.then_some(details)));
        return contents;
    }
    contents.extend(stderr.map(Content::text));
    if contents.is_empty() {
        let text = "Code executed successfully without output.";
        contents.push(Content::text(text));
    }
    contents
}

/// The tool without a provider. It keeps the tools, the files and the network of these options for ever.
///
/// # Errors
///
/// The workspace is no folder, or a limit is zero.
pub fn execute_code(
    sandboxes: Sandboxes,
    options: HyperlightOptions,
) -> Result<Tool, HyperlightError> {
    Ok(HyperlightCodeActProvider::new(sandboxes, options)?.tool())
}
