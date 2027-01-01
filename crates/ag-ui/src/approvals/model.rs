//! One question to a person about a call, and its life.

use std::fmt;

use agent_framework_core::types::{Content, Error, ErrorKind, JsonMap, Result};
use serde::Serialize;

/// The thread of an approval, and who can see it.
///
/// The id of the thread comes from the client. The scope comes from the server. Without a scope the thread belongs to
/// everybody: only a program for one person may do that.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ApprovalThread {
    scope: Option<String>,
    thread: String,
}

impl ApprovalThread {
    /// The key of a thread.
    ///
    /// # Errors
    ///
    /// The id of the thread is empty, or there is a scope and it is empty.
    pub fn new(scope: Option<&str>, thread: &str) -> Result<Self> {
        let refuse = |text: &str| Err(Error::new(ErrorKind::InvalidValue, text));
        if thread.is_empty() {
            return refuse("thread_id must be a non-empty string.");
        }
        if scope.is_some_and(str::is_empty) {
            return refuse("scope must be a non-empty string when provided.");
        }
        Ok(Self {
            scope: scope.map(str::to_owned),
            thread: thread.to_owned(),
        })
    }

    /// Who can see the thread.
    #[must_use]
    pub fn scope(&self) -> Option<&str> {
        self.scope.as_deref()
    }
}

/// The state of an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ApprovalStatus {
    /// A person must decide.
    Pending,
    /// A decision is there, and one run has the permission to use it. Nothing has started.
    Claimed,
    /// The tool can have started.
    Executing,
    /// The result is there.
    Settled,
    /// The person said no.
    Rejected,
    /// The person closed the question.
    Cancelled,
    /// Nobody answered in time.
    Expired,
    /// The tool can have run, and nobody knows its result. Nothing starts it again.
    Indeterminate,
}

impl ApprovalStatus {
    /// Is this the end? Then the approval permits nothing any more.
    #[must_use]
    pub const fn is_over(self) -> bool {
        !matches!(self, Self::Pending | Self::Claimed | Self::Executing)
    }

    /// Can the approval be forgotten after the short time for finished ones?
    #[must_use]
    pub const fn can_be_forgotten(self) -> bool {
        self.is_over() && !matches!(self, Self::Indeterminate)
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Claimed => "claimed",
            Self::Executing => "executing",
            Self::Settled => "settled",
            Self::Rejected => "rejected",
            Self::Cancelled => "cancelled",
            Self::Expired => "expired",
            Self::Indeterminate => "indeterminate",
        }
    }
}

impl fmt::Display for ApprovalStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Who runs an approved call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum ApprovalOwner {
    /// A tool of this server.
    Local,
    /// The model service.
    Hosted,
    /// The agent decides it later in its run, for example a workflow or a middleware with a queue.
    Deferred,
    /// Nobody here. For example a tool of the client.
    Unavailable,
}

impl fmt::Display for ApprovalOwner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Local => "local",
            Self::Hosted => "hosted",
            Self::Deferred => "deferred",
            Self::Unavailable => "unavailable",
        })
    }
}

/// The number of an approval in its store. Ids of the client and of the model service can repeat; this one cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ApprovalId(pub(super) u64);

/// A question that the server asks now.
#[derive(Clone, PartialEq)]
#[non_exhaustive]
pub struct NewApproval {
    /// Who runs the call.
    pub owner: ApprovalOwner,
    /// The thread. The same conversation can have a second id at the model service. All have the same scope.
    pub threads: Vec<ApprovalThread>,
    /// The id that the client answers.
    pub interrupt_id: String,
    /// The id that the model service gave to the call. It can repeat.
    pub call_id: String,
    /// The name of the tool.
    pub name: String,
    /// The arguments as sorted JSON without spaces.
    pub arguments: String,
    /// The names of the arguments that the program sets when the call runs. A person cannot change them, and does not see the values of
    /// the model for them.
    pub forced_arguments: Vec<String>,
    /// The id of this one call. Without it, it is `interrupt_id`.
    pub occurrence_id: Option<String>,
    /// Other ids of the question.
    pub aliases: Vec<String>,
    /// The id of the request in the session of the agent.
    pub request_id: Option<String>,
    /// Calls of the same answer that need no person and wait for this one, as requests.
    pub siblings: Vec<JsonMap>,
    /// The server of a tool that the model service runs.
    pub server_label: Option<String>,
    /// With a key the tool can run again after an interruption: it does its work only one time.
    pub retry_key: Option<String>,
    /// Must the client answer? No when the decision is already here and waits for others.
    pub asks_client: bool,
}

impl NewApproval {
    /// A question about a call in one thread.
    #[must_use]
    pub fn new(
        owner: ApprovalOwner,
        thread: ApprovalThread,
        interrupt_id: &str,
        call_id: &str,
        name: &str,
        arguments: &str,
    ) -> Self {
        Self {
            owner,
            threads: vec![thread],
            interrupt_id: interrupt_id.to_owned(),
            call_id: call_id.to_owned(),
            name: name.to_owned(),
            arguments: arguments.to_owned(),
            forced_arguments: Vec::new(),
            occurrence_id: None,
            aliases: Vec::new(),
            request_id: None,
            siblings: Vec::new(),
            server_label: None,
            retry_key: None,
            asks_client: true,
        }
    }
}

/// Shows no arguments: they can have the words of a person.
impl fmt::Debug for NewApproval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewApproval")
            .field("owner", &self.owner)
            .field("name", &self.name)
            .field("call_id", &self.call_id)
            .field("interrupt_id", &self.interrupt_id)
            .finish_non_exhaustive()
    }
}

/// What the server knows about one approval.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Approval {
    /// Its number.
    pub id: ApprovalId,
    /// The question.
    pub question: NewApproval,
    /// The id that the client must answer now. A second question about the same call has a new one.
    pub active_id: String,
    /// Its state.
    pub status: ApprovalStatus,
    /// What the person said.
    pub decision: Option<ApprovalDecision>,
    /// How it ended.
    pub outcome: Option<ApprovalOutcome>,
}

impl Approval {
    /// The id of this one call.
    #[must_use]
    pub fn occurrence_id(&self) -> &str {
        let id = self.question.occurrence_id.as_ref();
        id.unwrap_or(&self.question.interrupt_id)
    }

    pub(super) fn state(&self) -> QuestionState {
        QuestionState {
            interrupt_id: self.active_id.clone(),
            approval: Some(self.id),
            status: Some(self.status),
        }
    }

    /// Is it a yes that the agent keeps until the other questions of its batch have an answer?
    pub(super) fn is_kept(&self) -> bool {
        let is_yes = self.decision.as_ref().is_some_and(|it| it.is_yes);
        self.status == ApprovalStatus::Pending && !self.question.asks_client && is_yes
    }

    pub(super) fn permit(&self) -> Permit {
        Permit {
            approval: self.id,
            name: self.question.name.clone(),
            arguments: self.question.arguments.clone(),
            owner: self.question.owner,
            retry_key: self.question.retry_key.clone(),
        }
    }
}

/// The answer of a person to one question.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApprovalDecision {
    /// The id of the question.
    pub interrupt_id: String,
    /// Yes or no.
    pub is_yes: bool,
    /// The arguments to run with, as sorted JSON without spaces.
    pub arguments: Option<String>,
    /// The name of the tool that the person saw.
    pub name: Option<String>,
    /// The arguments that the person saw, when they changed them.
    pub original_arguments: Option<String>,
}

impl ApprovalDecision {
    /// An answer to a question with these arguments. An answer can also have none (`None`).
    #[must_use]
    pub fn new<'a>(
        interrupt_id: &str,
        is_yes: bool,
        arguments: impl Into<Option<&'a str>>,
    ) -> Self {
        Self {
            interrupt_id: interrupt_id.to_owned(),
            is_yes,
            arguments: arguments.into().map(str::to_owned),
            name: None,
            original_arguments: None,
        }
    }
}

/// Shows no arguments: they can have the words of a person.
impl fmt::Debug for ApprovalDecision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApprovalDecision")
            .field("interrupt_id", &self.interrupt_id)
            .field("is_yes", &self.is_yes)
            .finish_non_exhaustive()
    }
}

/// The permission to run one approved call, one time.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Permit {
    /// The approval.
    pub approval: ApprovalId,
    /// The name of the tool.
    pub name: String,
    /// The arguments to run with.
    pub arguments: String,
    /// Who runs the call.
    pub owner: ApprovalOwner,
    /// The key that makes a second try safe.
    pub retry_key: Option<String>,
}

/// Shows no arguments: they can have the words of a person.
impl fmt::Debug for Permit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Permit")
            .field("approval", &self.approval)
            .field("name", &self.name)
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

/// How an approval ended. The same decision again gives the same outcome.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ApprovalOutcome {
    /// The approval.
    pub approval: ApprovalId,
    /// The result of the call, to show it again. Behind it are the results of the calls that waited beside it.
    pub results: Vec<Content>,
    /// All that the call gave.
    pub contents: Vec<Content>,
    /// What the stored question must become.
    pub question: QuestionState,
}

/// What the server knows about a question in a stored conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct QuestionState {
    /// The id of the question.
    pub interrupt_id: String,
    /// The approval. Nothing when the server does not know it.
    pub approval: Option<ApprovalId>,
    /// Its state.
    pub status: Option<ApprovalStatus>,
}

impl QuestionState {
    /// The state of a question.
    #[must_use]
    pub fn new(
        interrupt_id: impl Into<String>,
        approval: Option<ApprovalId>,
        status: Option<ApprovalStatus>,
    ) -> Self {
        Self {
            interrupt_id: interrupt_id.into(),
            approval,
            status,
        }
    }

    /// Does the server not know this question?
    #[must_use]
    pub const fn is_missing(&self) -> bool {
        self.status.is_none()
    }

    /// Must the question go away from the screen?
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.status.is_none_or(ApprovalStatus::is_over)
    }
}

/// What a group of decisions gave.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decided {
    /// The new permissions.
    pub permits: Vec<Permit>,
    /// Outcomes of decisions that came a second time.
    pub kept: Vec<ApprovalOutcome>,
    /// What the stored questions must become.
    pub questions: Vec<QuestionState>,
}

/// Why an approval does not go on.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApprovalError {
    /// The server does not know the question.
    Missing,
    /// The store has no room. Nothing that waits is thrown away.
    Full,
    /// The tool can have run. A second try is not safe.
    Uncertain,
    /// Another run uses the decision now.
    NotPending(ApprovalStatus),
    /// Nobody claimed the approval.
    NotClaimed(ApprovalStatus),
    /// The tool did not start, so there is no result.
    NotExecuting(ApprovalStatus),
    /// Somebody else must run the call.
    WrongOwner(ApprovalOwner),
    /// The decision or the question does not fit.
    Refused(String),
}

impl fmt::Display for ApprovalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => f.write_str("The approval is not known, or it ended some time ago."),
            Self::Full => {
                f.write_str("Approval state capacity is exhausted by protected occurrences.")
            }
            Self::Uncertain => f.write_str(
                "Approval execution outcome is indeterminate; automatic retry is unsafe.",
            ),
            Self::NotPending(status) => {
                write!(f, "Approval occurrence is not pending: {status}.")
            }
            Self::NotClaimed(status) => {
                write!(f, "Approval occurrence is not claimed: {status}.")
            }
            Self::NotExecuting(status) => {
                write!(f, "Approval occurrence is not executing: {status}.")
            }
            Self::WrongOwner(owner) => {
                write!(
                    f,
                    "Approval occurrence belongs to the {owner} transition owner."
                )
            }
            Self::Refused(text) => f.write_str(text),
        }
    }
}

impl std::error::Error for ApprovalError {}

impl From<ApprovalError> for Error {
    fn from(error: ApprovalError) -> Self {
        let text = error.to_string();
        Self::new(ErrorKind::AgentInvalidRequest, text)
    }
}
