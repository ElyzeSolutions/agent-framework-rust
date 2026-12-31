//! How a tool call ends without a normal result.

use std::error::Error as StdError;
use std::fmt;

use agent_framework_types::{Content, Error, ErrorKind};

/// Why arguments are wrong. It names the place and the rule, and never the value.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ArgumentError {
    /// The place, for example `address.city`. A name that the schema does not know is `*`.
    pub path: String,
    /// The rule, for example `is required`.
    pub rule: String,
    /// The whole text of the check. It can hold a value of the model, so `Debug` leaves it out.
    pub detail: String,
}

impl ArgumentError {
    /// An error about one place.
    pub fn new(
        path: impl Into<String>,
        rule: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            rule: rule.into(),
            detail: detail.into(),
        }
    }
}

impl From<&serde_json::Error> for ArgumentError {
    fn from(error: &serde_json::Error) -> Self {
        Self::new("*", "has the wrong type", error.to_string())
    }
}

impl fmt::Debug for ArgumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArgumentError")
            .field("path", &self.path)
            .field("rule", &self.rule)
            .finish_non_exhaustive()
    }
}

impl fmt::Display for ArgumentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Argument '{}' {}.", self.path, self.rule)
    }
}

/// The end of a tool call without a normal result.
///
/// `?` turns each normal error into [`ToolError::Failed`]. So this type is not a [`std::error::Error`] itself.
#[derive(Debug)]
#[non_exhaustive]
pub enum ToolError {
    /// The tool failed. The model gets a fixed text and can go on.
    Failed(Error),
    /// The arguments are wrong. The tool did not run.
    InvalidArguments(ArgumentError),
    /// A limit, or a tool without code. The tool did not run.
    Refused(String),
    /// The tool needs a person first, for example a consent. The run pauses with these contents.
    NeedsInput(Vec<Content>),
    /// The run ends in order after this batch. The other calls of the batch finish. The contents are the result of this call.
    EndRun(Option<Vec<Content>>),
    /// It is not safe to go on. The other calls stop, results that are finished stay, and the caller gets the error.
    Abort(Error),
}

impl ToolError {
    /// The tool failed with this error.
    pub fn failed(error: impl StdError + Send + Sync + 'static) -> Self {
        Self::from(error)
    }

    /// The tool failed with this text. The text stays in the process, unless the program shows it to the model.
    pub fn message(text: impl Into<String>) -> Self {
        Self::Failed(Error::new(ErrorKind::ToolExecution, text))
    }
}

impl From<ArgumentError> for ToolError {
    fn from(error: ArgumentError) -> Self {
        Self::InvalidArguments(error)
    }
}

impl<E: StdError + Send + Sync + 'static> From<E> for ToolError {
    fn from(error: E) -> Self {
        let error: Box<dyn StdError + Send + Sync> = Box::new(error);
        match error.downcast::<Error>() {
            // An agent inside the tool stopped because it is not safe to go on. That holds for the outer run too.
            Ok(error) if error.kind() == ErrorKind::MiddlewareFailure => Self::Abort(*error),
            Ok(error) => Self::Failed(*error),
            Err(error) => Self::Failed(Error::other(error)),
        }
    }
}
