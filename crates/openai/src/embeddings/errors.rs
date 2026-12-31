//! Errors of the service in the kinds of an embedding client. The way to the service is the one of the chat clients.

use agent_framework_core::types::{Error, ErrorKind};
use http::StatusCode;

use crate::response::ServiceError;

/// The same error for a caller that did not ask a chat model. The cause of the new error is the old one, with all its details.
pub(super) fn of_service(error: Error) -> Error {
    let kind = match error.kind() {
        ErrorKind::ChatClient => {
            let cause = error.downcast_ref::<ServiceError>();
            kind_of(cause.and_then(|cause| cause.status))
        }
        ErrorKind::ChatClientContentFilter | ErrorKind::ChatClientInvalidRequest => {
            ErrorKind::IntegrationInvalidRequest
        }
        _ => return error,
    };
    let text = error.message();
    let text = text.replacen("complete the prompt", "make the embeddings", 1);
    Error::new(kind, text).with_source(error)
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
