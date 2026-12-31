//! Writes down which tools the model saw, for an evaluation of the answer.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, JsonMap, TOOL_DEFINITIONS};
use agent_framework_core::{
    AgentStream, ChatContext, ExposedTools, Middleware, MiddlewareFuture, Next,
};
use futures_util::StreamExt as _;

/// The innermost chat middleware: it sees the tools after all other middleware changed them.
#[derive(Clone, Default)]
pub(super) struct ToolRecord(Arc<Mutex<ExposedTools>>);

impl Middleware<ChatContext> for ToolRecord {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        let mut seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        seen.record(&context.request.options.tools);
        drop(seen);
        Box::pin(async move { next.run(context).await })
    }
}

impl ToolRecord {
    pub(super) fn write_to(&self, answer: &mut AgentResponse) {
        let seen = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        seen.write_to(&mut answer.additional_properties);
    }
}

/// Adds one last update with the record, so a reader who joins the updates has it too.
pub(super) fn with_last_update(stream: AgentStream) -> AgentStream {
    let stop = stream.stop_token().clone();
    AgentStream::generate_with(stop, |out| async move {
        let mut inner = stream;
        let mut state = None;
        while let Some(update) = inner.next().await {
            let update = update?;
            state = update.operation_state;
            out.send(update).await;
        }
        let answer = inner.finish().await?;
        if let Some(definitions) = answer.additional_properties.get(TOOL_DEFINITIONS) {
            let mut properties = JsonMap::new();
            properties.insert(TOOL_DEFINITIONS.to_owned(), definitions.clone());
            out.send(AgentResponseUpdate {
                // Without them, the joined answer looks like a finished one, or like one whose end nobody knows.
                continuation_token: answer.continuation_token.clone(),
                operation_state: state,
                additional_properties: Some(properties),
                ..AgentResponseUpdate::default()
            })
            .await;
        }
        Ok(answer)
    })
}
