//! Names errors in the way of all runners.

use agent_framework_core::types::{Error, ErrorKind};
use versus::RunError;

/// The error of a turn.
pub(crate) fn describe(error: &Error) -> RunError {
    RunError {
        kind: kind(error.kind()).to_owned(),
        type_name: format!("{:?}", error.kind()),
        text: error.to_string(),
    }
}

fn kind(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::MiddlewareFailure => "middleware_failure",
        ErrorKind::ChatClientInvalidRequest => "invalid_request",
        ErrorKind::ChatClientContentFilter => "content_filter",
        ErrorKind::ResponseInvalidated => "response_invalidated",
        kind if kind.is_chat_client() => "model_request_failed",
        // The loop uses this kind for a call with a name that no tool has. All other errors of tools go to the model.
        ErrorKind::Tool => "unknown_tool",
        ErrorKind::TimedOut => "timeout",
        ErrorKind::InvalidValue | ErrorKind::InvalidArguments => "invalid_value",
        ErrorKind::Other => "other",
        _ => "framework",
    }
}
