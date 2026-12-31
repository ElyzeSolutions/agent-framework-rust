//! The code of a tool that runs on a server.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap};
use agent_framework_core::{BoxFuture, ToolBody, ToolContext, ToolError};

use super::Core;
use super::call::Listed;
use super::catalog::Definition;
use crate::RemoteKind;
use crate::questions::Run;
use crate::result::Budget;

pub(crate) struct RemoteBody {
    pub(crate) core: Arc<Core>,
    pub(crate) definition: Definition,
    /// The person who got the tool in a list.
    pub(crate) principal: Option<String>,
    /// What the settings said about the tool. `false`: it runs without the yes of a person.
    pub(crate) needs_approval: bool,
}

impl RemoteBody {
    async fn run(&self, arguments: JsonMap, context: &ToolContext) -> Result<Vec<Content>, Error> {
        let remote = self.definition.get();
        let name = remote.remote_name();
        let values = &context.values;
        let answer: Result<_, Error> = match remote.kind() {
            RemoteKind::Prompt => {
                let prompt = self.core.get_prompt(name, Some(&remote), arguments, values);
                let (text, label) = prompt.await?;
                let contents = text.map(|text| vec![Content::text(text)]);
                Ok((contents, label))
            }
            RemoteKind::Tool => {
                let properties = &context.result_properties;
                let keep = |key, value| properties.set(key, value);
                let listed = Listed {
                    remote: &remote,
                    principal: self.principal.as_deref(),
                    needs_approval: self.needs_approval,
                };
                let run = Run {
                    values,
                    progress: Some(&context.progress),
                };
                let call = self.core.call_tool(name, Some(listed), arguments, run);
                let called = call.await?;
                let label = called.label();
                let budget = Budget::of(&context.run_id);
                Ok((
                    called.into_contents(&self.core.settings, &budget, keep),
                    label,
                ))
            }
        };
        let (contents, label) = answer?;
        let source = (Some(context), Some(&*remote));
        self.core.guarded(source, label.as_ref(), contents)
    }
}

impl ToolBody for RemoteBody {
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(
            async move { until_stopped(&context, Box::pin(self.run(arguments, &context))).await },
        )
    }
}

/// A failure, or the contents for the person who must do something first.
fn tool_error(error: Error) -> ToolError {
    if error.kind() == ErrorKind::UserInputRequired
        && let Some(contents) = error.detail::<Vec<Content>>()
    {
        return ToolError::NeedsInput(contents.clone());
    }
    ToolError::Failed(error)
}

/// Works until somebody stops the run. A stop drops the request, and the server gets a notice of it.
pub(crate) async fn until_stopped(
    context: &ToolContext,
    work: impl Future<Output = Result<Vec<Content>, Error>>,
) -> Result<Vec<Content>, ToolError> {
    tokio::select! {
        result = work => result.map_err(tool_error),
        reason = context.stop.stopped() => {
            let text = format!("The run was stopped: {}", reason.as_str());
            Err(ToolError::Failed(Error::new(ErrorKind::Cancelled, text)))
        }
    }
}
