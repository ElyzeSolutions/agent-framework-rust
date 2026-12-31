//! What the hosts for an agent share: where the agent comes from, and what a request asks from it.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{Agent, BoxFuture, ChatOptions, IntoMessages};

use crate::InvalidHostedRequest;
use crate::config::wrong;

/// One turn, as a parser of a program gives it.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct ParsedAgentRequest {
    /// The new messages.
    pub messages: Vec<Message>,
    /// Options for this run. They win over the ones of the agent, so give only what a caller may choose.
    pub options: ChatOptions,
    /// Whether the caller reads a stream. `None`: as the request says.
    pub stream: Option<bool>,
    /// Whether the answer goes on in the background. `None`: as the request says.
    pub background: Option<bool>,
}

/// Messages of a person are not for a log.
impl fmt::Debug for ParsedAgentRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ParsedAgentRequest")
            .field("messages", &self.messages.len())
            .field("stream", &self.stream)
            .field("background", &self.background)
            .finish_non_exhaustive()
    }
}

impl ParsedAgentRequest {
    /// A turn with these messages.
    pub fn new(messages: impl IntoMessages) -> Self {
        Self {
            messages: messages.into_messages(),
            ..Self::default()
        }
    }

    /// Adds options for the run.
    #[must_use]
    pub fn with_options(mut self, options: ChatOptions) -> Self {
        self.options = options;
        self
    }

    /// Says whether the caller reads a stream.
    #[must_use]
    pub const fn with_stream(mut self, stream: bool) -> Self {
        self.stream = Some(stream);
        self
    }

    /// Says whether the answer goes on in the background.
    #[must_use]
    pub const fn with_background(mut self, background: bool) -> Self {
        self.background = Some(background);
        self
    }
}

/// What a host does with fields of a request that its own parser does not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ExtraFields {
    /// Nothing.
    Ignore,
    /// It writes their names into the log.
    #[default]
    Warn,
    /// It refuses the request.
    Refuse,
}

impl ExtraFields {
    /// Follows the rule for these names.
    ///
    /// # Errors
    ///
    /// There is such a field and the rule is [`Refuse`](Self::Refuse).
    pub fn check<'a>(
        self,
        names: impl IntoIterator<Item = &'a str>,
        protocol: &str,
    ) -> std::result::Result<(), InvalidHostedRequest> {
        // The caller writes the names, so a log line gets only the start of them.
        let names: BTreeSet<&str> = names.into_iter().collect();
        if self == Self::Ignore || names.is_empty() {
            return Ok(());
        }
        let count = names.len();
        let mut names: String = names.into_iter().collect::<Vec<_>>().join(", ");
        if let Some((end, _)) = names.char_indices().nth(500) {
            names.truncate(end);
            names.push_str("...");
        }
        let text = format!(
            "These {protocol} request fields are not allowed by the default input parser: {names}."
        );
        if self == Self::Refuse {
            let text = format!("{text} Supply parse_input to consume them.");
            return Err(InvalidHostedRequest::new(text));
        }
        // Safe in a log: `escape_debug` is about the names of fields, at most 500 letters, and has no value of a field.
        tracing::warn!(
            count,
            "{} They will be ignored. Supply parse_input to consume them.",
            text.escape_debug()
        );
        Ok(())
    }
}

type Make<R> = dyn Fn(Arc<R>) -> BoxFuture<'static, Result<Arc<dyn Agent>>> + Send + Sync;

/// Where a host gets its agent: one agent for all requests, or a new one for each request `R`.
pub struct AgentSource<R> {
    kind: Kind<R>,
    /// The id that the program gave. Without one, the id of a ready agent counts.
    id: Option<Arc<str>>,
}

enum Kind<R> {
    Ready(Arc<dyn Agent>),
    Each(Arc<Make<R>>),
}

impl<R> Clone for AgentSource<R> {
    fn clone(&self) -> Self {
        let kind = match &self.kind {
            Kind::Ready(agent) => Kind::Ready(Arc::clone(agent)),
            Kind::Each(make) => Kind::Each(Arc::clone(make)),
        };
        let id = self.id.clone();
        Self { kind, id }
    }
}

impl<R> fmt::Debug for AgentSource<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.kind {
            Kind::Ready(_) => "AgentSource::Ready",
            Kind::Each(_) => "AgentSource::Each",
        })
    }
}

impl<R: Send + Sync + 'static> AgentSource<R> {
    /// One agent for all requests. It must keep nothing about a user outside of the session.
    ///
    /// # Errors
    ///
    /// The agent is a workflow, or it has one behind a tool, see [`Agent::state_ids`]. All requests would share its memory. The hosts for
    /// workflows also keep its saved states and its open questions.
    pub fn new<A: Agent + 'static>(agent: A) -> Result<Self> {
        refuse_workflow(&agent)?;
        Ok(Self::from_shared(Arc::new(agent)))
    }

    /// The same as [`new`](Self::new), for an agent that others use too. The server refuses the same agents then, see
    /// [`FoundryServer::serve_agent`](crate::FoundryServer::serve_agent).
    #[must_use]
    pub fn from_shared(agent: Arc<dyn Agent>) -> Self {
        Self::of(Kind::Ready(agent))
    }

    const fn of(kind: Kind<R>) -> Self {
        Self { kind, id: None }
    }

    /// Names the agent. A server with several protocols needs it for a function, because it cannot see which agent the function makes.
    /// Give all protocols the same id, and only when they serve the same agent.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<Arc<str>>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The id that [`with_id`](Self::with_id) gave, or the one of the ready agent.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        let own = || self.shared().map(|agent| &*agent.info().id);
        self.id.as_deref().or_else(own)
    }

    /// A new agent for each request, for example with tools that have the rights of its user.
    ///
    /// An [`InvalidHostedRequest`] of the function goes to the caller, each other error only into the log.
    pub fn from_factory<A, F>(make: impl Fn(Arc<R>) -> F + Send + Sync + 'static) -> Self
    where
        A: Agent + 'static,
        F: Future<Output = Result<A>> + Send + 'static,
    {
        Self::of(Kind::Each(Arc::new(move |request| {
            let agent = make(request);
            Box::pin(async move {
                let agent = agent.await?;
                refuse_workflow(&agent)?;
                Ok(Arc::new(agent) as Arc<dyn Agent>)
            })
        })))
    }

    /// The one agent for all requests. Nothing for a function that makes a new agent each time.
    #[must_use]
    pub fn shared(&self) -> Option<&Arc<dyn Agent>> {
        match &self.kind {
            Kind::Ready(agent) => Some(agent),
            Kind::Each(_) => None,
        }
    }

    /// The agent for this request.
    ///
    /// # Errors
    ///
    /// The function of the program failed.
    pub async fn agent(&self, request: &Arc<R>) -> Result<Arc<dyn Agent>> {
        match &self.kind {
            Kind::Ready(agent) => Ok(Arc::clone(agent)),
            Kind::Each(make) => make(Arc::clone(request)).await,
        }
    }
}

/// A workflow remembers something outside of the session, also when another agent is around it.
pub(crate) fn refuse_workflow(agent: &dyn Agent) -> Result<()> {
    if agent.keeps_state() {
        return Err(wrong(
            "Agent hosts do not support WorkflowAgent, also not behind a tool of the agent, and no other agent that keeps the state of its \
             conversation itself. Use ResponsesWorkflowHost or InvocationsWorkflowHost with a function that gives a new Workflow.",
        ));
    }
    Ok(())
}
