//! One error type for the whole framework.

use std::any::Any;
use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;

/// A result with the error of the framework.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// What went wrong, for a program that must decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ErrorKind {
    /// An agent failed for a reason that has no kind of its own.
    Agent,
    /// The agent refused the credentials.
    AgentInvalidAuth,
    /// The request to the agent has a mistake.
    AgentInvalidRequest,
    /// The agent gave an answer that it must not give.
    AgentInvalidResponse,
    /// A content filter stopped the agent.
    AgentContentFilter,
    /// A chat client failed for a reason that has no kind of its own.
    ChatClient,
    /// The provider took back an answer that was not complete. Its tool calls must not run.
    ResponseInvalidated,
    /// The provider refused the credentials.
    ChatClientInvalidAuth,
    /// The request to the provider has a mistake.
    ChatClientInvalidRequest,
    /// The provider gave an answer that the client cannot use.
    ChatClientInvalidResponse,
    /// A content filter of the provider stopped the answer.
    ChatClientContentFilter,
    /// Another service failed, for example a store or a memory service.
    Integration,
    /// Another service refused the credentials.
    IntegrationInvalidAuth,
    /// The request to another service has a mistake.
    IntegrationInvalidRequest,
    /// Another service gave an answer that nobody can use, for example too few vectors.
    IntegrationInvalidResponse,
    /// The part that the program uses does not have this feature, for example a store without this kind of search.
    Unsupported,
    /// A content cannot be read, joined or converted.
    Content,
    /// Two contents are two different items. A caller keeps both.
    AdditionMismatch,
    /// A tool cannot run, for example because it has no function or reached its limit.
    Tool,
    /// A tool failed while it ran.
    ToolExecution,
    /// A tool needs an answer of a person. [`Error::detail`] holds the contents for the person.
    UserInputRequired,
    /// The arguments of the model do not fit the tool.
    InvalidArguments,
    /// A middleware is used in a wrong way.
    Middleware,
    /// A middleware stopped the run because it cannot vouch for the result.
    MiddlewareFailure,
    /// A setting is missing.
    SettingNotFound,
    /// A value has the right type and a wrong content.
    InvalidValue,
    /// A value has a wrong type.
    InvalidType,
    /// Reading or writing saved data failed.
    Storage,
    /// A workflow cannot run, or is used in a wrong way.
    Workflow,
    /// The graph of a workflow has a mistake. It is found before the workflow runs.
    WorkflowValidation,
    /// A checkpoint cannot be saved, read or used for this workflow.
    WorkflowCheckpoint,
    /// A workflow still had messages after its last allowed round.
    WorkflowConvergence,
    /// Somebody stopped the work.
    Cancelled,
    /// The work took longer than its limit.
    TimedOut,
    /// An error of the program that uses the framework. [`Error::source`] holds it.
    Other,
}

impl ErrorKind {
    /// True for each failure of a chat client.
    #[must_use]
    pub const fn is_chat_client(self) -> bool {
        matches!(
            self,
            Self::ChatClient
                | Self::ResponseInvalidated
                | Self::ChatClientInvalidAuth
                | Self::ChatClientInvalidRequest
                | Self::ChatClientInvalidResponse
                | Self::ChatClientContentFilter
        )
    }

    /// True for each failure that says "this content is not usable" or "these two contents do not join".
    #[must_use]
    pub const fn is_content(self) -> bool {
        matches!(self, Self::Content | Self::AdditionMismatch)
    }
}

type Shared = Arc<dyn Any + Send + Sync>;

/// An error of the framework.
///
/// A clone is the same error, not a copy. So a stream can give its error to the reader and keep it for the next question.
#[derive(Clone)]
pub struct Error(Arc<Inner>);

struct Inner {
    kind: ErrorKind,
    message: String,
    source: Option<Arc<dyn StdError + Send + Sync>>,
    details: Vec<Shared>,
}

impl Error {
    /// Makes an error of a kind. The message is for a person.
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self(Arc::new(Inner {
            kind,
            message: message.into(),
            source: None,
            details: Vec::new(),
        }))
    }

    /// Wraps an error of your program. It goes through all layers unchanged; [`Error::downcast_ref`] finds it.
    pub fn other(error: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        let source: Arc<dyn StdError + Send + Sync> = Arc::from(error.into());
        Self(Arc::new(Inner {
            kind: ErrorKind::Other,
            message: source.to_string(),
            source: Some(source),
            details: Vec::new(),
        }))
    }

    /// Adds the error that caused this one.
    #[must_use]
    pub fn with_source(self, source: impl Into<Box<dyn StdError + Send + Sync>>) -> Self {
        self.change(|inner| inner.source = Some(Arc::from(source.into())))
    }

    /// Adds a value for a program, for example the part of the answer that exists already. One value for each type.
    #[must_use]
    pub fn with_detail<T: Any + Send + Sync>(self, detail: T) -> Self {
        self.change(|inner| {
            inner.details.retain(|known| !known.is::<T>());
            inner.details.push(Arc::new(detail));
        })
    }

    fn change(self, change: impl FnOnce(&mut Inner)) -> Self {
        let mut inner = Arc::try_unwrap(self.0).unwrap_or_else(|shared| Inner {
            kind: shared.kind,
            message: shared.message.clone(),
            source: shared.source.clone(),
            details: shared.details.clone(),
        });
        change(&mut inner);
        Self(Arc::new(inner))
    }

    /// The kind of the error.
    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.0.kind
    }

    /// The message, without the cause.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.0.message
    }

    /// The value of this type that [`Error::with_detail`] added.
    #[must_use]
    pub fn detail<T: Any + Send + Sync>(&self) -> Option<&T> {
        self.0
            .details
            .iter()
            .find_map(|detail| detail.downcast_ref())
    }

    /// Finds an error of this type in the chain of causes.
    #[must_use]
    pub fn downcast_ref<T: StdError + 'static>(&self) -> Option<&T> {
        let mut next = self.source();
        while let Some(error) = next {
            if let Some(found) = error.downcast_ref() {
                return Some(found);
            }
            next = error.source();
        }
        None
    }

    /// True when both values are the same error, not only equal ones.
    #[must_use]
    pub fn is_same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.message)
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = f.debug_struct("Error");
        debug
            .field("kind", &self.0.kind)
            .field("message", &self.0.message);
        if let Some(source) = &self.0.source {
            debug.field("source", source);
        }
        debug.finish_non_exhaustive()
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.0
            .source
            .as_ref()
            .map(|source| -> &(dyn StdError + 'static) { source.as_ref() })
    }
}

impl From<serde_json::Error> for Error {
    fn from(error: serde_json::Error) -> Self {
        Self::new(ErrorKind::InvalidValue, error.to_string()).with_source(error)
    }
}
