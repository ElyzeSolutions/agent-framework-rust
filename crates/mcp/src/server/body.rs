//! The code of a tool that runs on a server.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap};
use agent_framework_core::{BoxFuture, ToolBody, ToolContext, ToolError};

use super::Core;
use super::catalog::Definition;
use crate::result::Budget;
use crate::{RemoteKind, ServerAnswer};

pub(crate) struct RemoteBody {
    pub(crate) core: Arc<Core>,
    pub(crate) definition: Definition,
}

impl RemoteBody {
    async fn run(&self, arguments: JsonMap, context: &ToolContext) -> Result<Vec<Content>, Error> {
        let remote = self.definition.get();
        let name = remote.remote_name();
        let values = &context.values;
        let answer: Result<_, Error> = match remote.kind() {
            RemoteKind::Prompt => {
                let (text, label) = self.core.get_prompt(name, arguments, values).await?;
                let contents = text.map(|text| vec![Content::text(text)]);
                Ok((contents, label))
            }
            RemoteKind::Tool => {
                let properties = &context.result_properties;
                let keep = |key, value| properties.set(key, value);
                let call = self.core.call_tool(name, Some(&remote), arguments, values);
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
        let answer = ServerAnswer {
            context: Some(context),
            remote: Some(&remote),
            label: label.as_ref(),
        };
        self.core.settings.guarded(answer, contents)
    }
}

impl ToolBody for RemoteBody {
    fn call(
        &self,
        arguments: JsonMap,
        context: ToolContext,
    ) -> BoxFuture<'_, Result<Vec<Content>, ToolError>> {
        Box::pin(async move { until_stopped(&context, self.run(arguments, &context)).await })
    }
}

/// Works until somebody stops the run. A stop drops the request, and the server gets a notice of it.
pub(crate) async fn until_stopped(
    context: &ToolContext,
    work: impl Future<Output = Result<Vec<Content>, Error>>,
) -> Result<Vec<Content>, ToolError> {
    tokio::select! {
        result = work => result.map_err(ToolError::Failed),
        reason = context.stop.stopped() => {
            let text = format!("The run was stopped: {}", reason.as_str());
            Err(ToolError::Failed(Error::new(ErrorKind::Cancelled, text)))
        }
    }
}
