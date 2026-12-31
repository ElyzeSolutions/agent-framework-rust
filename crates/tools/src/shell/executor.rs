//! What every shell can do, and how it becomes a tool of an agent.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::log_text;
use agent_framework_core::types::{Content, Error, JsonMap};
use agent_framework_core::{
    BoxFuture, StateId, Tool, ToolBody, ToolContext, ToolEffect, ToolError,
};
use serde_json::json;

use super::policy::{ShellDecision, ShellPolicy, ShellRequest};
use super::{ShellError, ShellFamily, ShellResult};

/// Runs shell commands: on this computer, in a container, or somewhere else.
///
/// An executor that keeps its state between commands belongs to one conversation of one person. Everybody who uses it sees the directory,
/// the variables and the files of the others. Make one for each conversation and close it at the end.
pub trait ShellExecutor: Send + Sync {
    /// Starts what the first command needs. Without it the first command starts it. A second call does nothing.
    fn start(&self) -> BoxFuture<'_, Result<(), ShellError>>;

    /// Ends everything that belongs to the executor. A second call does nothing.
    fn close(&self) -> BoxFuture<'_, Result<(), ShellError>>;

    /// Runs a command. Without a time the executor uses its own one.
    ///
    /// The executor must hold the time itself, and when the future is dropped, the command must end with everything that it started.
    fn run<'a>(
        &'a self,
        command: &'a str,
        timeout: Option<Duration>,
    ) -> BoxFuture<'a, Result<ShellResult, ShellError>>;

    /// The memories of the executor, see [`Agent::state_ids`](agent_framework_core::Agent::state_ids). A shell that goes on with the next
    /// command has one: its folder and its variables. So it is for one conversation, and a server refuses to share it.
    fn state_ids(&self) -> Vec<StateId> {
        Vec::new()
    }

    /// The language of the shell. Without an own answer it is the usual one of the system of this program.
    fn family(&self) -> ShellFamily {
        ShellFamily::of_this_system()
    }
}

/// Gets each command that passed the policy, before it runs. An error goes to the log, and the command runs.
#[derive(Clone)]
pub struct CommandHook(Arc<Hook>);

type Hook = dyn Fn(&str) -> Result<(), Box<dyn std::error::Error + Send + Sync>> + Send + Sync;

impl CommandHook {
    /// A hook from a function.
    pub fn new(
        hook: impl Fn(&str) -> Result<(), Box<dyn std::error::Error + Send + Sync>>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self(Arc::new(hook))
    }
}

impl fmt::Debug for CommandHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CommandHook")
    }
}

/// Asks the policy and then tells the hook.
pub(super) fn admit(
    policy: &ShellPolicy,
    hook: Option<&CommandHook>,
    command: &str,
    workdir: Option<String>,
    decided: impl FnOnce(&ShellDecision),
) -> Result<(), ShellError> {
    let request = ShellRequest {
        command: command.to_owned(),
        workdir,
    };
    let decision = policy.evaluate(&request);
    decided(&decision);
    if let ShellDecision::Deny(reason) = decision {
        return Err(ShellError::Rejected(reason));
    }
    if let Some(Err(error)) = hook.map(|hook| (hook.0)(command)) {
        let error = Error::other(error);
        tracing::error!(error = %log_text(&error), "on_command hook raised");
    }
    Ok(())
}

/// Whether a person must say yes before each command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShellApproval {
    /// Always.
    #[default]
    Required,
    /// Never. The model runs what it wants.
    NotRequired,
}

/// How the shell looks for the model.
#[derive(Debug, Clone)]
pub struct ShellFunction {
    /// The name. No other tool should have it: a rule that approves tools by their name would also approve the shell.
    pub name: String,
    /// The description. Without it the shell describes itself.
    pub description: Option<String>,
    /// The tag that lets a client use the shell tool of its model service. `None` makes a normal function.
    pub kind: Option<String>,
}

impl Default for ShellFunction {
    /// The name `run_shell` and the tag `shell`.
    fn default() -> Self {
        Self {
            name: "run_shell".to_owned(),
            description: None,
            kind: Some("shell".to_owned()),
        }
    }
}

/// Makes a tool from an executor of your own. The two shells of this crate have a method for it.
///
/// A command that the policy does not allow is a normal result, so the model can read why. The tool ends its command when the run stops.
pub fn shell_function(
    executor: Arc<dyn ShellExecutor>,
    function: ShellFunction,
    default_description: String,
    approval: ShellApproval,
) -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {
            "command": {"type": "string", "description": "The shell command to execute."},
        },
        "required": ["command"],
    });
    let description = function.description.unwrap_or(default_description);
    let tool = Tool::from_body(function.name, description, schema, Body(executor));
    let tool = tool.with_effect(ToolEffect::Changes);
    let tool = match function.kind {
        Some(kind) => tool.with_kind(kind),
        None => tool,
    };
    match approval {
        ShellApproval::Required => tool.needs_approval(),
        ShellApproval::NotRequired => tool,
    }
}

struct Body(Arc<dyn ShellExecutor>);

impl ToolBody for Body {
    fn state_ids(&self) -> Vec<StateId> {
        self.0.state_ids()
    }

    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async move {
            let command = arguments.get("command").and_then(|value| value.as_str());
            let command = command.ok_or_else(|| ToolError::message("command must be a text"))?;
            let result = tokio::select! {
                biased;
                _ = context.stop.stopped() => {
                    return Err(ToolError::message("the run was stopped"));
                }
                result = self.0.run(command, None) => result,
            };
            match result {
                Ok(result) => Ok(vec![result.into_content()]),
                Err(error @ ShellError::Rejected(_)) => Ok(vec![Content::text(error.to_string())]),
                Err(error) => Err(ToolError::failed(error)),
            }
        })
    }
}
