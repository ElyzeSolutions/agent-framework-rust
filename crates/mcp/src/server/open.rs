//! Opens a link, and opens it again after a loss.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use tokio::task::JoinSet;
use tracing::instrument::WithSubscriber as _;

use super::Core;
use super::connection::{Connection, Open};
use super::host::{Host, Opening};
use crate::McpError;
use crate::elicitation::Elicitation;
use crate::link::{LinkSetup, McpHost, McpLink, McpRequest, Target};
use crate::trace::Subject;

impl Core {
    /// Gives the open link of a connection, or opens one.
    pub(crate) async fn open(self: &Arc<Self>, connection: &Arc<Connection>) -> Result<Arc<Open>> {
        let mut place = connection.open.lock().await;
        if let Some(open) = &*place {
            if self.has_given_link || !open.link.is_closed() {
                return Ok(Arc::clone(open));
            }
            tracing::info!(
                server = self.settings.name,
                "the MCP connection ended, opening a new one"
            );
        }
        if let Some(old) = place.take() {
            // The server ended it. What is left of it closes too, for example its process.
            drop(connection.retire(old));
        }
        // In a box: it is rare and large, and each call of a tool would carry its room.
        let open = Box::pin(self.establish(connection))
            .await
            .map_err(|cause| {
                let text = match self.connector.target() {
                    Target::Process { command } => {
                        format!("Failed to create MCP session for server '{command}': {cause}")
                    }
                    _ => format!("Failed to create MCP session: {cause}"),
                };
                self.explained(cause, ErrorKind::Tool, text)
            })?;
        *place = Some(Arc::clone(&open));
        Ok(open)
    }

    /// The error for a failure of the server, or the one that the program gives for it.
    pub(crate) fn explained(&self, cause: McpError, kind: ErrorKind, text: String) -> Error {
        let explain = self.settings.explain.as_ref();
        let own = explain.and_then(|explain| explain(&cause));
        own.unwrap_or_else(|| cause.into_error(kind, text))
    }

    /// Makes a new link in place of `failed`. It does nothing when somebody did it already.
    ///
    /// `closes` is the count from before the work that failed: when the program closed the connection since then, it stays closed.
    pub(crate) async fn recover(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
        failed: &Arc<Open>,
        closes: u64,
        operation: &str,
        cause: McpError,
    ) -> Result<()> {
        if self.has_given_link {
            let text = format!(
                "MCP connection lost during {operation}. The active Client is caller-owned and cannot be recreated by \
                 Agent Framework. Create a replacement connection and MCP tool instance."
            );
            return Err(cause.into_error(ErrorKind::ToolExecution, text));
        }
        let mut place = connection.open.lock().await;
        if connection.closes() != closes {
            return Err(interrupted(cause));
        }
        if place
            .as_ref()
            .is_some_and(|open| open.generation != failed.generation)
        {
            return Ok(());
        }
        tracing::info!(
            server = self.settings.name,
            operation,
            "the MCP connection was lost, opening a new one"
        );
        if let Some(old) = place.take() {
            // It frees what the old link still holds, for example its process. Only a close of the server waits for that.
            drop(connection.retire(old));
        }
        // In a box: it is rare and large, and each call of a tool would carry its room.
        let open = Box::pin(self.establish(connection))
            .await
            .map_err(|cause| {
                let text = if matches!(cause, McpError::TimedOut(_)) {
                    format!("Timed out recovering the MCP connection after {operation}.")
                } else {
                    format!("Failed to reconnect to MCP server after {operation}: {cause}")
                };
                self.explained(cause, ErrorKind::ToolExecution, text)
            })?;
        if connection.closes() != closes {
            // The program closed the connection while the new link opened. It must not find an open link after that.
            // A task of its own does it, so it also closes when the caller goes away.
            let _ = connection.retire(open).await;
            return Err(interrupted(McpError::Closed));
        }
        *place = Some(open);
        Ok(())
    }

    async fn establish(
        self: &Arc<Self>,
        connection: &Arc<Connection>,
    ) -> Result<Arc<Open>, McpError> {
        let host = Arc::new(Host::new(self, connection));
        let opening = Opening::new(Arc::clone(&host));
        let shared: Arc<dyn McpHost> = Arc::<Host>::clone(&host);
        let setup = LinkSetup {
            host: shared,
            headers: connection.headers.clone(),
            offers_sampling: self.settings.sampling.is_some(),
            offers_forms: self.settings.elicitation.is_some(),
            offers_addresses: self
                .settings
                .elicitation
                .as_ref()
                .is_some_and(Elicitation::takes_addresses),
            offers_tasks: self.settings.tasks.is_some(),
            max_response_bytes: self.settings.max_response_bytes.get(),
            log_level: self.settings.log_level.clone(),
            protocol_version: self.settings.protocol_version.clone(),
        };
        let span = self.trace.span("initialize", Subject::Nothing);
        let connect = connection
            .pauses
            .in_time(self.settings.request_timeout, self.connect(setup));
        let link = connect.await.inspect_err(|cause| {
            // All runs share the connection, so the switch of the process counts.
            let telemetry = Telemetry::process();
            self.trace
                .fail(telemetry, &span, cause.name(), &cause.to_string());
        })?;
        if let Some(version) = &link.facts().protocol_version {
            // Safe in a span: `version` is the one of the protocol.
            span.record("mcp.protocol.version", version.as_str());
        }
        drop(span);
        let open = Arc::new(Open {
            link,
            host,
            generation: self.last_generation.fetch_add(1, Ordering::AcqRel) + 1,
            has_no_ping: AtomicBool::new(false),
            is_new: AtomicBool::new(true),
            in_use: tokio::sync::RwLock::new(()),
            closed: tokio::sync::OnceCell::new(),
        });
        self.set_log_level(&open).await;
        self.start_watch(connection, &open).await;
        opening.done();
        Ok(open)
    }

    /// Opens a link in a task of its own, outside of all spans.
    ///
    /// The SDK keeps the span around it for the whole life of the connection. That span, and each span around it, would end only when the
    /// connection ends, so nobody would see the run that opened it.
    async fn connect(&self, setup: LinkSetup) -> Result<Arc<dyn McpLink>, McpError> {
        let connector = Arc::clone(&self.connector);
        // The set ends the task when the caller goes away.
        let mut task = JoinSet::new();
        task.spawn(async move { connector.connect(setup).await }.with_current_subscriber());
        match task.join_next().await {
            Some(Ok(link)) => link,
            Some(Err(end)) if end.is_panic() => std::panic::resume_unwind(end.into_panic()),
            _ => Err(McpError::Closed),
        }
    }

    /// Tells the server which lines of its log to send. Only the old protocol has this request.
    async fn set_log_level(&self, open: &Open) {
        let facts = open.link.facts();
        let Some(level) = &self.settings.log_level else {
            return;
        };
        if !facts.logging || !facts.is_legacy {
            return;
        }
        let level = level.clone();
        let request = open.link.request(McpRequest::SetLogLevel { level });
        let limit = self.settings.request_timeout;
        if let Err(cause) = open.host.pauses.in_time(limit, request).await {
            let cause = cause.into_error(ErrorKind::Tool, "Failed to set the log level.");
            tracing::warn!(
                server = self.settings.name,
                cause = %self.trace.log_text(&cause),
                "the MCP server did not take the log level"
            );
        }
    }
}

fn interrupted(cause: McpError) -> Error {
    let text = "MCP connection recovery was interrupted by close().";
    cause.into_error(ErrorKind::ToolExecution, text)
}

/// An error of a connection for a program that does not know this crate.
pub(crate) fn failed(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ToolExecution, text)
}
