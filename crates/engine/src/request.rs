//! What a run needs, and what it gives.

use std::sync::Arc;

use agent_framework_core::transcript::{MessageList, Transcript};
use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Message};
use agent_framework_core::{
    ChatOptions, Compaction, Delivery, FinalReason, MessageSource, MiddlewareSet, ResponseStream,
    RunLimits, RunObserver, Session, StopToken, Values,
};

use crate::{HeldTurn, RequestKeys, StoppedRun};

/// The stream of a run: live updates, and one [`LoopAnswer`].
pub type LoopStream = ResponseStream<ChatResponseUpdate, LoopAnswer>;

/// The session of a run, and what it may decide.
#[derive(Debug, Clone, Default)]
pub enum RunSession {
    /// No session.
    #[default]
    None,
    /// The caller gave the session. Only this one holds approvals: the caller can bring it back with the answer of a person.
    Caller(Session),
    /// The framework made the session for this run, for example because a middleware needs one.
    Private(Session),
}

impl RunSession {
    /// The session, for tools and middleware.
    #[must_use]
    pub fn get(&self) -> Option<&Session> {
        match self {
            Self::None => None,
            Self::Caller(session) | Self::Private(session) => Some(session),
        }
    }
}

/// Who keeps the history of the conversation. It decides what a failed run must write into its session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum HistoryOwner {
    /// Nobody said it, for example in a direct call. The service keeps the history when its answers have a conversation id.
    #[default]
    Unknown,
    /// The program keeps the history. The session gets the results of each batch before the next model call.
    Program,
}

/// Everything that one run needs.
#[derive(Clone, Default)]
pub struct LoopRequest {
    /// The conversation, with the new input at its end. The loop never changes a message of the caller.
    pub messages: MessageList,
    /// The options of each model call.
    pub options: ChatOptions,
    /// The session.
    pub session: RunSession,
    /// Who keeps the history.
    pub history: HistoryOwner,
    /// The marks of the messages that the caller sent. They are needed when a provider changed the messages: the caller sends its own
    /// ones again after an error. [`RunInput`](crate::RunInput) gives them. Without marks, the input in `messages` counts.
    #[doc(hidden)]
    pub request_keys: RequestKeys,
    /// Earlier turns of the session that wait behind the [`SaveGate`](crate::SaveGate) of this run. While there are some, a middleware wrote
    /// the input, and the session does not keep its texts: they can repeat an answer that nobody allowed.
    #[doc(hidden)]
    pub waiting: Vec<HeldTurn>,
    /// Values of the program for tools, middleware and the transport.
    pub values: Values,
    /// Middleware of this run. It is inside of the middleware of the settings. The loop does not use its agent part.
    pub middleware: MiddlewareSet,
    /// How the service sends its answers. With [`Delivery::Whole`] the run has no updates.
    pub delivery: Delivery,
    /// The limits of this run, in the place of the limits of the settings.
    pub limits: Option<RunLimits>,
    /// How a request to the model becomes smaller.
    pub compaction: Compaction,
    /// Stops the run in order: finished results stay, and the caller gets them with the error.
    pub stop: StopToken,
    /// Gets the question and the half answer when the run ends too early. Only a run with a session of the caller, whose history the
    /// program keeps, has something for it.
    #[doc(hidden)]
    pub stopped_run: Option<StoppedRun>,
    /// Gets each event of the run. The run waits for it.
    pub observer: Option<Arc<dyn RunObserver>>,
    /// Messages that arrive while the run works.
    pub late_messages: Option<Arc<dyn MessageSource>>,
}

impl LoopRequest {
    /// A run with these messages.
    pub fn new(messages: impl Into<MessageList>, options: ChatOptions) -> Self {
        Self {
            messages: messages.into(),
            options,
            ..Self::default()
        }
    }

    /// Uses a session of the caller.
    #[must_use]
    pub fn with_session(mut self, session: &Session) -> Self {
        self.session = RunSession::Caller(session.clone());
        self
    }

    /// Adds middleware inside of the middleware that is there.
    #[must_use]
    pub fn with_middleware(mut self, middleware: MiddlewareSet) -> Self {
        self.middleware.extend(middleware);
        self
    }

    /// Chooses how the service sends its answers.
    #[must_use]
    pub fn with_delivery(mut self, delivery: Delivery) -> Self {
        self.delivery = delivery;
        self
    }
}

/// Why a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum RunEnd {
    /// The model gave its answer.
    #[default]
    Answered,
    /// A limit was reached. The model gave its last answer without tools.
    Limited(FinalReason),
    /// The run waits for a person or for the caller: an approval, a call that the caller runs, or another request in the answer.
    Paused,
    /// A tool or a middleware ended the run after its batch.
    EndedByTool,
}

/// What a run gives.
#[derive(Debug, Clone, Default)]
pub struct LoopAnswer {
    /// All new messages of the run in order, the facts of the last answer, and the tokens of all model calls.
    pub response: ChatResponse,
    /// Why the run ended.
    pub end: RunEnd,
    /// The conversation as the last model call got it, with all decisions of compaction. It does not have the last answer.
    pub conversation: Transcript,
    /// Calls of an earlier run that got their results now, and that the conversation did not have. A history saves this message
    /// before the input of the run: a service refuses a result without its call.
    pub recalled: Option<Message>,
    /// Which messages of the conversation are new ones of the answer.
    pub(crate) made_places: crate::compacted::MadePlaces,
}
