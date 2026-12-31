//! What a caller learns about a failed run.

use agent_framework_core::telemetry::{Telemetry, error_name, log_text};
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_hosting::HostError;
use rmcp::model::{CallToolResult, ContentBlock, ErrorData};

/// The result of a failed run. The reason can have an address, a name or a part of a request, so it goes only into the log, and there
/// only when the program allows private data.
///
/// An [`ErrorData`] in the error is meant for the caller: a tool or an agent of the program made it.
pub(crate) fn failed(tool: &str, error: &Error) -> Result<CallToolResult, ErrorData> {
    if let Some(own) = error.downcast_ref::<ErrorData>() {
        return Err(own.clone());
    }
    let kind = error_name(error);
    if error.kind() == ErrorKind::Cancelled {
        tracing::debug!("MCP tool stopped (tool={tool}).");
    } else if Telemetry::process().is_sensitive() {
        tracing::error!(error = %log_text(error), "MCP tool failed (tool={tool}, error_type={kind}).");
    } else {
        tracing::error!("MCP tool failed (tool={tool}, error_type={kind}).");
    }
    let mut text = format!("Error executing tool {tool}");
    if let Some(told) = error.downcast_ref::<HostError>() {
        // A `HostError` has only a text for the caller.
        text = format!("{text}: {told}");
    }
    Ok(CallToolResult::error(vec![ContentBlock::text(text)]))
}
