//! Makes our errors from those of the HTTP client.

use std::error::Error as StdError;

use rmcp::transport::streamable_http_client::StreamableHttpError;

use crate::{McpError, Refusal};

type HttpError = StreamableHttpError<reqwest::Error>;

/// Our error for one cause. `None`: it is not of the HTTP client, or it says nothing that we know.
pub(super) fn known(error: &(dyn StdError + 'static)) -> Option<McpError> {
    let found = error.downcast_ref::<HttpError>().and_then(http_error);
    found.or_else(|| error.downcast_ref::<reqwest::Error>().map(client_error))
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
