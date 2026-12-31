//! A server as a source of tools of an agent.

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Session, Tool, ToolSource, Values};

use super::McpServer;

/// An agent takes one server directly. For several servers, of which one can be down, use an [`McpToolset`](crate::McpToolset).
impl ToolSource for McpServer {
    fn tools<'a>(
        &'a self,
        values: &'a Values,
        session: Option<&'a Session>,
    ) -> BoxFuture<'a, Result<Vec<Tool>>> {
        Box::pin(self.tools(values, session))
    }

    /// The tools of the open connection. A server with [`Credentials`](crate::Credentials) has none here: each person has their own.
    fn known_tools(&self) -> Vec<Tool> {
        self.shared_tools()
    }

    /// Connects. A server with [`Credentials`](crate::Credentials) waits for the first run, because only a run says who asks.
    fn open(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if self.core().settings.credentials.is_some() {
                return Ok(());
            }
            self.connect(&Values::new()).await
        })
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            self.close().await;
            Ok(())
        })
    }
}
