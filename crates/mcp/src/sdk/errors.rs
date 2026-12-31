//! Makes our errors from those of the SDK.

use std::error::Error as StdError;

use rmcp::ServiceError;
use rmcp::model::ErrorData;
use rmcp::service::ClientInitializeError;

use crate::McpError;

pub(super) fn request_error(error: &ServiceError) -> McpError {
    match error {
        ServiceError::McpError(error) => rpc(error),
        ServiceError::TransportClosed => McpError::Lost,
        ServiceError::TransportSend(source) => {
            transport_error(source).unwrap_or_else(|| McpError::Other(source.to_string()))
        }
        ServiceError::Timeout { timeout } => McpError::TimedOut(*timeout),
        ServiceError::ResponseTooLarge { max_line_length } => McpError::TooLarge {
            limit: *max_line_length,
        },
        other => McpError::Other(other.to_string()),
    }
}

pub(super) fn connect_error(error: &ClientInitializeError) -> McpError {
    match error {
        ClientInitializeError::JsonRpcError(error) => rpc(error),
        // The first try was with the new protocol. The second one tells more.
        ClientInitializeError::LegacyFallbackFailed { fallback, .. } => connect_error(fallback),
        ClientInitializeError::TransportError { error: source, .. } => {
            transport_error(source).unwrap_or_else(|| McpError::Other(source.to_string()))
        }
        ClientInitializeError::ResponseTooLarge { max_line_length } => McpError::TooLarge {
            limit: *max_line_length,
        },
        other => McpError::Other(other.to_string()),
    }
}

fn rpc(error: &ErrorData) -> McpError {
    McpError::Rpc {
        code: error.code.0.into(),
        message: error.message.to_string(),
        data: error.data.clone(),
    }
}

/// Looks for a cause that we know. The text of an unknown one can hold a part of the answer, never a header.
fn transport_error(error: &(dyn StdError + 'static)) -> Option<McpError> {
    let mut next = Some(error);
    while let Some(error) = next {
        #[cfg(feature = "http")]
        if let Some(found) = super::http_errors::known(error) {
            return Some(found);
        }
        if let Some(error) = error.downcast_ref::<std::io::Error>() {
            return Some(McpError::Other(error.to_string()));
        }
        next = error.source();
    }
    None
}
