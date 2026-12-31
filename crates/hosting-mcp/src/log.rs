//! What a server tells its client while it works.
//!
//! The protocol marks its log messages as old, but clients of today still show them.
#![allow(
    deprecated,
    reason = "clients of protocol 2025-11-25 and 2026-07-28 still read log messages"
)]

use std::sync::atomic::{AtomicU8, Ordering};

use rmcp::RoleServer;
use rmcp::model::{LoggingLevel, LoggingMessageNotificationParam};
use rmcp::service::RequestContext;

/// No client asked for messages.
const NOTHING: u8 = u8::MAX;

/// The least important messages that the client of one connection wants.
#[derive(Debug)]
pub(crate) struct ClientLog(AtomicU8);

impl Default for ClientLog {
    fn default() -> Self {
        Self(AtomicU8::new(NOTHING))
    }
}

/// Each connection has a server of its own, which is a clone. What one client wants is not for the next one.
impl Clone for ClientLog {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl ClientLog {
    pub(crate) async fn set(&self, level: LoggingLevel, context: &RequestContext<RoleServer>) {
        self.0.store(level as u8, Ordering::Relaxed);
        let name = serde_json::to_value(level).unwrap_or_default();
        let text = format!(
            "Log level set to {}",
            name.as_str().unwrap_or("another level")
        );
        self.send(level, text, context).await;
    }

    /// Sends one message when the client wants it. It goes to a caller, so the text must have no private data.
    pub(crate) async fn send(
        &self,
        level: LoggingLevel,
        text: impl Into<String>,
        context: &RequestContext<RoleServer>,
    ) {
        // Since protocol 2026-07-28 each request says it. Before, a request of its own does.
        let is_old = context
            .protocol_version()
            .is_none_or(|version| version.has_initialize());
        let wanted = match context.meta.log_level() {
            Some(wanted) => wanted as u8,
            None if is_old => self.0.load(Ordering::Relaxed),
            None => NOTHING,
        };
        if (level as u8) < wanted || wanted == NOTHING {
            return;
        }
        let message = LoggingMessageNotificationParam::new(level, text.into().into());
        // The work does not depend on it: a client that went away reads no message.
        if context.peer.notify_logging_message(message).await.is_err() {
            tracing::debug!("An MCP client did not get a log message.");
        }
    }
}
