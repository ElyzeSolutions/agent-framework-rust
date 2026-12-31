//! What the caller learns when an answer fails.

use std::borrow::Cow;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{
    ConflictKind, InvalidHostedRequest, WorkflowConflict, is_session_conflict,
};

use crate::answer::End;

pub(crate) type Result<T, E = Failure> = std::result::Result<T, E>;

const PROMPT: &str = "invalid_prompt";
const SERVER: &str = "server_error";
const INTERNAL: &str = "An internal server error occurred.";
pub(crate) const LOCKED: &str = "conversation_locked";
pub(crate) const LOCKED_TEXT: &str =
    "Another process is currently operating on this conversation. Please retry in a few seconds.";

/// Why an answer failed. The message is for the caller, the error only for the log.
#[derive(Debug)]
pub(crate) struct Failure {
    code: &'static str,
    message: Cow<'static, str>,
    error: Option<Error>,
    /// The step of a workflow turn.
    phase: Option<&'static str>,
}

impl Failure {
    fn new(code: &'static str, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            code,
            message: message.into(),
            error: None,
            phase: None,
        }
    }

    /// The caller did something wrong, and the text says what.
    pub(crate) fn prompt(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(PROMPT, message)
    }

    /// The agent or its settings are wrong in a way that the caller can know.
    pub(crate) fn public(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new(SERVER, message)
    }

    /// Another request works in this conversation.
    pub(crate) fn locked() -> Self {
        Self::new(LOCKED, LOCKED_TEXT)
    }

    /// An error with a reason that only the log gets.
    pub(crate) fn internal(error: Error) -> Self {
        Self {
            error: Some(error),
            ..Self::new(SERVER, INTERNAL)
        }
    }

    /// The same for a text of this crate.
    pub(crate) fn broken(reason: impl Into<Cow<'static, str>>) -> Self {
        Self::internal(Error::new(ErrorKind::Agent, reason.into()))
    }

    /// Says in which step of a workflow turn it was. The caller learns the step instead of the reason.
    pub(crate) fn at(self, phase: &'static str) -> Self {
        if self.phase.is_some() || self.is_stop() {
            return self;
        }
        let conflict = self.error.as_ref().and_then(WorkflowConflict::find);
        let (code, message) = match conflict {
            Some(conflict) if conflict.kind() == ConflictKind::Advanced => {
                (LOCKED, conflict.message().into())
            }
            Some(conflict) => (PROMPT, conflict.message().into()),
            None if self.error.is_some() => {
                let text = format!(
                    "Native workflow {phase} failed. Validate the typed input and current scoped continuation, or start a fresh \
                     workflow lineage."
                );
                (SERVER, text.into())
            }
            None => (self.code, self.message),
        };
        Self {
            code,
            message,
            error: self.error,
            phase: Some(phase),
        }
    }

    pub(crate) const fn phase(&self) -> Option<&'static str> {
        self.phase
    }

    pub(crate) fn code(&self) -> &'static str {
        self.code
    }

    pub(crate) fn message(&self) -> &str {
        &self.message
    }

    /// The error behind it, for the log.
    pub(crate) const fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// Somebody stopped the work.
    pub(crate) fn stopped() -> Self {
        Self::internal(Error::new(ErrorKind::Cancelled, "The work was stopped."))
    }

    pub(crate) fn is_stop(&self) -> bool {
        let error = self.error.as_ref();
        error.is_some_and(|error| error.kind() == ErrorKind::Cancelled)
    }

    /// The same as an error of the framework. A text for the caller stays one.
    pub(crate) fn into_error(self) -> Error {
        match self.error {
            Some(error) => error,
            None => InvalidHostedRequest::new(self.message.into_owned()).into(),
        }
    }

    pub(crate) fn to_end(&self) -> End {
        End::Failed {
            code: self.code.to_owned(),
            message: self.message.clone().into_owned(),
        }
    }
}

impl From<InvalidHostedRequest> for Failure {
    fn from(refusal: InvalidHostedRequest) -> Self {
        Self::prompt(refusal.message().to_owned())
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        if let Some(refusal) = InvalidHostedRequest::find(&error) {
            return Self::prompt(refusal.message().to_owned());
        }
        if is_session_conflict(&error) {
            return Self::locked();
        }
        Self::internal(error)
    }
}
