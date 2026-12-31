//! Makes our errors from those of the SDK.

use std::error::Error as StdError;

use rmcp::ServiceError;
use rmcp::model::ErrorData;
use rmcp::service::ClientInitializeError;
use rmcp::transport::streamable_http_client::StreamableHttpError;

use crate::{McpError, Refusal};

type HttpError = StreamableHttpError<reqwest::Error>;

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
        if let Some(found) = error.downcast_ref::<HttpError>().and_then(http_error) {
            return Some(found);
        }
        if let Some(error) = error.downcast_ref::<reqwest::Error>() {
            return Some(client_error(error));
        }
        if let Some(error) = error.downcast_ref::<std::io::Error>() {
            return Some(McpError::Other(error.to_string()));
        }
        next = error.source();
    }
    None
}

fn http_error(error: &HttpError) -> Option<McpError> {
    Some(match error {
        HttpError::AuthRequired(error) => McpError::SignInNeeded {
            challenge: Some(error.www_authenticate_header.clone()),
        },
        HttpError::InsufficientScope(error) => McpError::Forbidden {
            challenge: Some(error.www_authenticate_header.clone()),
        },
        HttpError::HttpStatus(error) => McpError::Http {
            status: error.status,
            retry_after: error.retry_after.clone(),
        },
        HttpError::ResponseBodyTooLarge { max_size } => McpError::TooLarge { limit: *max_size },
        HttpError::SessionExpired => McpError::Closed,
        HttpError::TransportChannelClosed
        | HttpError::UnexpectedEndOfStream
        | HttpError::SessionRecoveryTimeout => McpError::Lost,
        HttpError::Client(error) => client_error(error),
        HttpError::UnexpectedServerResponse(text) => return status_error(text),
        _ => return None,
    })
}

/// What the server wants, when it refused the headers of the person. `None`: it is another error, or new headers cannot help.
pub(super) fn refusal(error: &HttpError) -> Option<Refusal> {
    match http_error(error)? {
        McpError::SignInNeeded { challenge } => Some(Refusal::sign_in(challenge.as_deref())),
        McpError::Forbidden { challenge } => Refusal::rights(challenge.as_deref()?),
        _ => None,
    }
}

/// The SDK gives some HTTP errors only as `HTTP 401 Unauthorized: body`. The body does not go on: a server can write anything there.
fn status_error(text: &str) -> Option<McpError> {
    let status = text.strip_prefix("HTTP ")?.get(..3)?.parse().ok()?;
    Some(match status {
        401 => McpError::SignInNeeded { challenge: None },
        403 => McpError::Forbidden { challenge: None },
        status => McpError::Http {
            status,
            retry_after: None,
        },
    })
}

fn client_error(error: &reqwest::Error) -> McpError {
    if error.is_connect() {
        // The request did not go out.
        McpError::Closed
    } else if error.is_redirect() {
        McpError::Other("The MCP server sent a redirect that is not allowed.".into())
    } else if error.is_builder() {
        McpError::Other("The request to the MCP server cannot be built.".into())
    } else {
        McpError::Lost
    }
}
