//! Clients and agents that write what they do to the log.

use std::sync::Arc;

use agent_framework_core::telemetry::{Telemetry, error_name, names};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, Error,
    ErrorKind, Message, Result,
};
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, BoxFuture, ChatClient, ChatOptions, ChatRequest,
    ChatStream, ClientInfo, HostNote, OwnState, ResponseStream, RunRequest, Session, StreamWatch,
    Tool,
};
use serde_json::Value;
use tracing::{Level, debug, error, trace};

use crate::content;

/// A client that writes a log line when a request starts and when it ends.
///
/// The lines have the level debug, and an error has the level error. With the level trace and with [`Telemetry::is_sensitive`], they
/// also have the messages, each part of a stream and the text of an error. Without this switch no line has private data.
///
/// This is for a program without a place for spans. [`ObservedClient`](crate::ObservedClient) tells more.
#[derive(Clone)]
pub struct LoggedClient(Arc<dyn ChatClient>);

impl LoggedClient {
    /// Writes about this client.
    pub fn new(next: impl ChatClient + 'static) -> Self {
        Self::from_shared(Arc::new(next))
    }

    /// The same for a client that others use too.
    #[must_use]
    pub fn from_shared(next: Arc<dyn ChatClient>) -> Self {
        Self(next)
    }
}

impl ChatClient for LoggedClient {
    fn info(&self) -> &ClientInfo {
        self.0.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let telemetry = Telemetry::of(&request.call.values);
        let watch = Watch::start("Request to the model", telemetry, || {
            content::messages(request.messages.visible(), None)
        });
        watch.around(|| self.0.respond(request))
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.0.close()
    }

    fn web_search_tool(&self) -> Option<Tool> {
        self.0.web_search_tool()
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        self.0.shell_tool(tool)
    }
}

/// An agent that writes a log line when a run starts and when it ends. The lines are as the ones of [`LoggedClient`].
#[derive(Clone)]
pub struct LoggedAgent(Arc<dyn Agent>);

impl LoggedAgent {
    /// Writes about this agent.
    pub fn new(next: impl Agent + 'static) -> Self {
        Self::from_shared(Arc::new(next))
    }

    /// The same for an agent that others use too.
    #[must_use]
    pub fn from_shared(next: Arc<dyn Agent>) -> Self {
        Self(next)
    }
}

impl Agent for LoggedAgent {
    fn info(&self) -> &AgentInfo {
        self.0.info()
    }

    fn tools(&self) -> Vec<Tool> {
        self.0.tools()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let telemetry = Telemetry::of(&request.values);
        let watch = Watch::start("Run of the agent", telemetry, || {
            content::messages(&request.input, None)
        });
        watch.around(|| self.0.respond(request))
    }

    fn session_keys(&self) -> Vec<String> {
        self.0.session_keys()
    }

    fn approval_keys(&self) -> Vec<String> {
        self.0.approval_keys()
    }

    fn provider_keys(&self) -> Vec<String> {
        self.0.provider_keys()
    }

    fn history_keys(&self) -> Vec<String> {
        self.0.history_keys()
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        self.0.note(session, note)
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        self.0.own_state()
    }

    fn runs_middleware(&self) -> bool {
        self.0.runs_middleware()
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.0.setup()
    }

    fn keeps_state(&self) -> bool {
        self.0.keeps_state()
    }

    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        self.0.service_keeps(options)
    }
}

/// Writes about one request or one run. When it is dropped before the end, somebody stopped the work.
pub(crate) struct Watch {
    work_name: &'static str,
    has_content: bool,
    is_over: bool,
}

/// A thing that a log line can show.
trait Told {
    fn told(&self) -> String;
}

pub(crate) fn parts(contents: &[Content]) -> String {
    Value::from_iter(contents.iter().map(content::part)).to_string()
}

impl Told for ChatResponseUpdate {
    fn told(&self) -> String {
        parts(&self.contents)
    }
}

impl Told for AgentResponseUpdate {
    fn told(&self) -> String {
        parts(&self.contents)
    }
}

fn messages(messages: &[Message]) -> String {
    content::messages(messages, None)
}

impl Told for ChatResponse {
    fn told(&self) -> String {
        messages(&self.messages)
    }
}

impl Told for AgentResponse {
    fn told(&self) -> String {
        messages(&self.messages)
    }
}

impl Watch {
    pub(crate) fn start(
        work_name: &'static str,
        telemetry: &Telemetry,
        input: impl FnOnce() -> String,
    ) -> Self {
        let has_content = telemetry.is_sensitive() && tracing::enabled!(Level::TRACE);
        if has_content {
            // Safe in a log: `input` runs only when the switch for private data is on.
            trace!(messages = input(), "{work_name}: started.");
        } else {
            debug!("{work_name}: started.");
        }
        Self {
            work_name,
            has_content,
            is_over: false,
        }
    }

    fn around<U, F>(self, open: impl FnOnce() -> ResponseStream<U, F>) -> ResponseStream<U, F>
    where
        U: Told + Send + 'static,
        F: Told + Send + 'static,
    {
        open().watch(self)
    }

    /// The work is done, and this many things came out.
    pub(crate) fn counted(&mut self, count: usize) {
        self.is_over = true;
        debug!(count, "{}: completed.", self.work_name);
    }

    pub(crate) fn failed(&mut self, error: &Error) {
        self.is_over = true;
        let work_name = self.work_name;
        if error.kind() == ErrorKind::Cancelled {
            debug!("{work_name}: canceled.");
            return;
        }
        let name = error_name(error);
        // The text of an error can hold private data.
        let text = self.has_content.then(|| error.to_string());
        // Safe in a log: `text` is here only when the switch for private data is on.
        error!(
            { names::ERROR_TYPE } = name,
            error = text,
            "{work_name}: failed."
        );
    }
}

impl<U: Told + Send + 'static, F: Told + Send + 'static> StreamWatch<U, F> for Watch {
    fn update(&mut self, update: U) -> BoxFuture<'_, Result<U>> {
        if self.has_content {
            // Safe in a log: `told` runs only when the switch for private data is on.
            trace!(
                update = update.told(),
                "{}: received a part.", self.work_name
            );
        }
        Box::pin(std::future::ready(Ok(update)))
    }

    fn end(&mut self, end: Result<F>) -> BoxFuture<'_, Result<F>> {
        self.is_over = true;
        let work_name = self.work_name;
        match &end {
            Ok(answer) if self.has_content => {
                // Safe in a log: `told` runs only when the switch for private data is on.
                trace!(messages = answer.told(), "{work_name}: completed.");
            }
            Ok(_) => debug!("{work_name}: completed."),
            Err(error) => self.failed(error),
        }
        Box::pin(std::future::ready(end))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.is_over {
            debug!("{}: canceled.", self.work_name);
        }
    }
}
