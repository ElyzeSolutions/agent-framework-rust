//! Makes the messages of each request smaller, for a client without an agent.

use std::sync::Arc;

use agent_framework_compaction::{Phase, apply_compaction_with, check_history_is_local};
use agent_framework_core::types::Result;
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Compaction, CompactionContext,
};

/// Runs a strategy of compaction before each request.
///
/// The caller keeps its whole list of messages: only the request gets smaller. An agent does the same by itself, and its session
/// remembers what the strategy decided. So use this only for a client without an agent.
pub struct ReducedClient {
    next: Arc<dyn ChatClient>,
    compaction: Compaction,
}

impl ReducedClient {
    /// Makes the requests of this client smaller.
    pub fn new(next: impl ChatClient + 'static, compaction: Compaction) -> Self {
        Self {
            next: Arc::new(next),
            compaction,
        }
    }
}

impl ChatClient for ReducedClient {
    fn info(&self) -> &ClientInfo {
        self.next.info()
    }

    fn respond(&self, mut request: ChatRequest) -> ChatStream {
        let next = Arc::clone(&self.next);
        let compaction = self.compaction.clone();
        let caller = request.call.stop.clone();
        let mut stream = ChatStream::from_future(async move {
            if let Some(strategy) = &compaction.strategy {
                check_history_is_local(strategy.as_ref(), next.info(), &request.options)?;
            }
            let context = CompactionContext::new(request.call.clone());
            apply_compaction_with(&mut request.messages, &compaction, Phase::InRun, &context)
                .await?;
            Ok(next.respond(request))
        });
        stream.follow(&caller);
        stream
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.next.close()
    }
}
