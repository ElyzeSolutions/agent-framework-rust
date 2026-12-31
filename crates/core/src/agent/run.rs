//! A friendly way to run an agent.

use std::future::IntoFuture;
use std::sync::Arc;

use agent_framework_types::{AgentResponse, Result};

use super::{Agent, AgentStream, IntoMessages, RunRequest};
use crate::{
    BoxFuture, ChatOptions, Delivery, MessageSource, MiddlewareSet, RunLimits, RunObserver,
    Session, StopToken, Tool,
};

/// Runs each kind of agent.
pub trait AgentExt: Agent {
    /// Prepares a run. `.await` gives the whole answer, and [`Run::stream`] gives a stream.
    ///
    /// ```no_run
    /// # use agent_framework_core::{Agent, AgentExt, Session, types::Result};
    /// # async fn show(agent: &dyn Agent) -> Result<()> {
    /// let session = Session::new();
    /// let answer = agent.run("What is the capital of France?").session(&session).await?;
    /// println!("{}", answer.text());
    /// # Ok(())
    /// # }
    /// ```
    fn run(&self, input: impl IntoMessages) -> Run<'_, Self> {
        Run {
            agent: self,
            request: RunRequest::new(input),
        }
    }
}

impl<A: Agent + ?Sized> AgentExt for A {}

/// A run that did not start yet.
#[must_use = "a run does nothing before `.await` or `.stream()`"]
pub struct Run<'a, A: ?Sized> {
    agent: &'a A,
    pub(super) request: RunRequest,
}

impl<A: Agent + ?Sized> Run<'_, A> {
    /// Runs in this conversation.
    pub fn session(mut self, session: &Session) -> Self {
        self.request.session = Some(session.clone());
        self
    }

    /// Sets the options of this run.
    pub fn options(mut self, options: ChatOptions) -> Self {
        self.request.options = options;
        self
    }

    /// Adds a tool for this run.
    pub fn tool(mut self, tool: Tool) -> Self {
        self.request.options.tools.push(tool);
        self
    }

    /// Adds a value for tools, middleware and the transport. They find it by its type.
    pub fn value<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.request.values = self.request.values.with(value);
        self
    }

    /// Adds middleware for this run.
    pub fn middleware(mut self, middleware: MiddlewareSet) -> Self {
        self.request.middleware.extend(middleware);
        self
    }

    /// Sets the limits of this run.
    pub fn limits(mut self, limits: RunLimits) -> Self {
        self.request.limits = Some(limits);
        self
    }

    /// Stops the run in order when this token stops.
    pub fn stop(mut self, token: &StopToken) -> Self {
        self.request.stop = token.clone();
        self
    }

    /// Sees the events of the run.
    pub fn observer(mut self, observer: Arc<dyn RunObserver>) -> Self {
        self.request.observer = Some(observer);
        self
    }

    /// Takes messages from here while the run works.
    pub fn late_messages(mut self, source: Arc<dyn MessageSource>) -> Self {
        self.request.late_messages = Some(source);
        self
    }

    /// Runs with a stream: the model service sends its answers in parts.
    pub fn stream(self) -> AgentStream {
        self.agent.respond(self.request)
    }
}

impl<A: Agent + ?Sized> IntoFuture for Run<'_, A> {
    type Output = Result<AgentResponse>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    /// Runs and gives the whole answer. The model service sends its answers whole too.
    fn into_future(mut self) -> Self::IntoFuture {
        self.request.delivery = Delivery::Whole;
        Box::pin(self.stream().finish())
    }
}
