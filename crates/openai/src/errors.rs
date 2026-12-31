//! Errors of the service in the kinds of a client that asks no chat model. The way to the service is the one of the chat clients.

use agent_framework_core::types::{Error, ErrorKind};
use http::StatusCode;

use crate::response::{ContentFilterError, Interrupted, ServiceError};

/// The same error for a caller that did not ask a chat model. `work` says what the client did, for example "make the embeddings". The cause
/// of the new error is the old one.
pub(crate) fn of_service(error: Error, work: &str) -> Error {
    let kind = match error.kind() {
        ErrorKind::ChatClient => {
            let cause = error.downcast_ref::<ServiceError>();
            kind_of(cause.and_then(|cause| cause.status))
        }
        ErrorKind::ChatClientContentFilter | ErrorKind::ChatClientInvalidRequest => {
            ErrorKind::IntegrationInvalidRequest
        }
        ErrorKind::ChatClientInvalidResponse => ErrorKind::IntegrationInvalidResponse,
        _ => return error,
    };
    let text = error.message().replacen("complete the prompt", work, 1);
    let mut changed = Error::new(kind, text);
    if let Some(detail) = error.detail::<ContentFilterError>() {
        changed = changed.with_detail(detail.clone());
    }
    if let Some(detail) = error.detail::<Interrupted>() {
        changed = changed.with_detail(detail.clone());
    }
    changed.with_source(error)
}

fn kind_of(status: Option<StatusCode>) -> ErrorKind {
    match status.map_or(0, |status| status.as_u16()) {
        401 | 403 => ErrorKind::IntegrationInvalidAuth,
        // The same request can work later.
        408 | 409 | 429 => ErrorKind::Integration,
        400..500 => ErrorKind::IntegrationInvalidRequest,
        _ => ErrorKind::Integration,
    }
}
