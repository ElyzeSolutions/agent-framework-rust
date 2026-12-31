//! Runs the tools that a model calls in a live session.

mod call;
mod calls;
mod drive;
mod limits;
mod session;

use std::num::NonZeroU32;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{BoxFuture, Middleware, Tool, ToolCall};
use agent_framework_media::ServiceInfo;
use agent_framework_media::realtime::{
    RealtimeClient, RealtimeRequest, RealtimeSession, ServerMessageKind,
};

use session::ToolSession;

/// Runs the tools that the model calls in a live session.
///
/// The reader gets each message first, also the calls. Then the tool runs, its result goes to the model, and the model answers when
/// all tools are done. The reader gets the next messages while tools run. The tools work only while somebody reads the messages, and
/// a dropped reader stops them.
///
/// The stream of messages ends early, when the program must do something. The session stays open, and the next
/// [`receive`](RealtimeSession::receive) goes on. Tools that already run end first. That happens
///
/// - after a call of a tool without code here, and of a tool that needs an approval: send the result and let the model answer;
/// - after a message of the kind [`RealtimeToolClient::NEEDS_INPUT`]: a tool asks for a person, for example for a consent;
/// - when a tool or a middleware ended the run.
///
/// At a limit the model gets one answer without tools. The limits begin again when the person says something.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use agent_framework_clients::RealtimeToolClient;
/// use agent_framework_core::Tool;
/// use agent_framework_media::realtime::{RealtimeClient, RealtimeOptions, RealtimeRequest};
/// use futures_util::TryStreamExt as _;
///
/// # async fn run(client: Arc<dyn RealtimeClient>, weather: Tool) -> Result<(), agent_framework_core::types::Error> {
/// let client = RealtimeToolClient::new(client).runs_in_parallel(true);
/// let options = RealtimeOptions {
///     tools: Some(vec![weather]),
///     ..RealtimeOptions::default()
/// };
/// let session = client.open(RealtimeRequest::new(options)).await?;
/// let mut messages = session.receive();
/// while let Some(message) = messages.try_next().await? {
///     println!("{}", message.kind);
/// }
/// # Ok(())
/// # }
/// ```
pub struct RealtimeToolClient {
    next: Arc<dyn RealtimeClient>,
    rules: Rules,
}

/// How a session runs its tools.
#[derive(Clone)]
struct Rules {
    tools: Vec<Tool>,
    middleware: Vec<Arc<dyn Middleware<ToolCall>>>,
    max_rounds: u32,
    max_failed_rounds: u32,
    is_parallel: bool,
    shows_errors: bool,
    ends_on_unknown_calls: bool,
}

impl RealtimeToolClient {
    /// The kind of a message in which a tool asks for a person. Its item has the question.
    pub const NEEDS_INPUT: &'static str = "tool_needs_input";

    /// Runs the tools in the sessions of this client.
    pub fn new(next: impl RealtimeClient + 'static) -> Self {
        Self {
            next: Arc::new(next),
            rules: Rules {
                tools: Vec::new(),
                middleware: Vec::new(),
                max_rounds: 40,
                max_failed_rounds: 3,
                is_parallel: false,
                shows_errors: false,
                ends_on_unknown_calls: false,
            },
        }
    }

    /// Tools that can run and are not in the options of the session, for example because the service knows them already. They win
    /// over a tool of the session with the same name.
    #[must_use]
    pub fn with_tools(mut self, tools: impl IntoIterator<Item = Tool>) -> Self {
        self.rules.tools.extend(tools);
        self
    }

    /// Code around each call. The first one is the outer one.
    #[must_use]
    pub fn with_middleware(mut self, middleware: impl Middleware<ToolCall> + 'static) -> Self {
        self.rules.middleware.push(Arc::new(middleware));
        self
    }

    /// How many answers with calls can follow each other before the model must answer without tools. Without it: 40.
    #[must_use]
    pub fn with_max_rounds(mut self, max: NonZeroU32) -> Self {
        self.rules.max_rounds = max.get();
        self
    }

    /// How many answers with a failed call can follow each other before the model must answer without tools. Without it: 3.
    #[must_use]
    pub fn with_max_failed_rounds(mut self, max: NonZeroU32) -> Self {
        self.rules.max_failed_rounds = max.get();
        self
    }

    /// Calls run at the same time. Without it, one waits for the other.
    #[must_use]
    pub fn runs_in_parallel(mut self, is_parallel: bool) -> Self {
        self.rules.is_parallel = is_parallel;
        self
    }

    /// The model reads why a tool failed. The text can be private, so the model reads only a fixed text without this.
    #[must_use]
    pub fn shows_errors_to_model(mut self, shows: bool) -> Self {
        self.rules.shows_errors = shows;
        self
    }

    /// A call of a tool that nobody knows ends the stream of messages. Without it, the model reads that there is no such tool.
    #[must_use]
    pub fn ends_on_unknown_calls(mut self, ends: bool) -> Self {
        self.rules.ends_on_unknown_calls = ends;
        self
    }
}

impl RealtimeClient for RealtimeToolClient {
    fn info(&self) -> &ServiceInfo {
        self.next.info()
    }

    fn open(&self, request: RealtimeRequest) -> BoxFuture<'_, Result<Arc<dyn RealtimeSession>>> {
        Box::pin(async move {
            let call = request.call.clone();
            let session = self.next.open(request).await?;
            let session = ToolSession::new(session, self.rules.clone(), call);
            Ok(Arc::new(session) as Arc<dyn RealtimeSession>)
        })
    }
}

fn needs_input() -> ServerMessageKind {
    RealtimeToolClient::NEEDS_INPUT.into()
}
