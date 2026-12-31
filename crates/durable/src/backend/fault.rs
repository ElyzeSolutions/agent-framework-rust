//! Errors of the scheduler. Its texts can have the input of a call, so only the code goes on.

use agent_framework_core::types::{Error, ErrorKind};
use durabletask::ClientError;
use tonic::{Code, Status};

/// The error of the client for the action, for example "read the session".
pub(crate) fn fault(action: &str, error: &anyhow::Error) -> Error {
    let code = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<Status>())
        .map(Status::code);
    let known = error.downcast_ref::<ClientError>().copied();
    let code = code.or_else(|| known.and_then(code_of));
    match code {
        Some(code) => fault_of(action, code),
        None => Error::new(
            ErrorKind::Integration,
            format!("The scheduler could not {action}."),
        ),
    }
}

/// The error for a code.
pub(crate) fn fault_of(action: &str, code: Code) -> Error {
    let kind = match code {
        Code::InvalidArgument
        | Code::NotFound
        | Code::AlreadyExists
        | Code::FailedPrecondition
        | Code::OutOfRange => ErrorKind::InvalidValue,
        Code::Unauthenticated | Code::PermissionDenied => ErrorKind::IntegrationInvalidAuth,
        Code::Unimplemented => ErrorKind::Unsupported,
        Code::DeadlineExceeded => ErrorKind::TimedOut,
        Code::Cancelled => ErrorKind::Cancelled,
        _ => ErrorKind::Integration,
    };
    let reason = match code {
        Code::NotFound => "it does not exist".to_owned(),
        Code::AlreadyExists => "the id is in use".to_owned(),
        code => format!("code {code:?}"),
    };
    Error::new(kind, format!("The scheduler could not {action}: {reason}."))
}

fn code_of(error: ClientError) -> Option<Code> {
    Some(match error {
        ClientError::InvalidArgument => Code::InvalidArgument,
        ClientError::InstanceNotFound => Code::NotFound,
        ClientError::InvalidState | ClientError::NotCompleted => Code::FailedPrecondition,
        ClientError::DuplicateInstance => Code::AlreadyExists,
        ClientError::FeatureNotSupported => Code::Unimplemented,
        ClientError::Cancelled => Code::Cancelled,
        ClientError::DeadlineExceeded => Code::DeadlineExceeded,
        _ => return None,
    })
}
