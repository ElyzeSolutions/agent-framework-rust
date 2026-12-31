//! The settings of an executor.

use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent, ChatOptions, Values};

use super::events::{ArtifactWriter, EventWriter};
use super::executor::{A2AExecutor, Settings};
use super::request::Accepted;
use super::sessions::Sessions;

/// The settings of an [`A2AExecutor`].
#[must_use = "a builder makes nothing before `build`"]
pub struct A2AExecutorBuilder(Settings);

impl A2AExecutorBuilder {
    pub(super) fn new(agent: Arc<dyn Agent>) -> Self {
        Self(Settings {
            agent,
            stream: None,
            options: ChatOptions::default(),
            values: Values::new(),
            accepted: Accepted::default(),
            sessions: Sessions::default(),
            writer: Arc::new(|| Box::new(ArtifactWriter::new())),
            tells_errors: false,
        })
    }

    /// `true`: the task grows with each part of the answer. `false`: it gets whole messages.
    ///
    /// Without this setting the [`A2AServer`](super::A2AServer) looks at the request, and an executor in another server gives whole
    /// messages.
    pub fn stream(mut self, stream: bool) -> Self {
        self.0.stream = Some(stream);
        self
    }

    /// Options of each run.
    pub fn options(mut self, options: ChatOptions) -> Self {
        self.0.options = options;
        self
    }

    /// Values of each run. They win over the ones of a caller.
    pub fn values(mut self, values: Values) -> Self {
        self.0.values = values;
        self
    }

    /// Lets a caller set these JSON values for the tools of the agent. Without names it can set none.
    ///
    /// The values come from another program. A tool that decides with them who may do what must not trust them.
    pub fn accept_tool_values<N: Into<String>>(
        mut self,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let names = names.into_iter().map(Into::into);
        self.0.accepted.tool_values.extend(names);
        self
    }

    /// The same as [`accept_tool_values`](Self::accept_tool_values), for the values that a caller sends for the model client.
    pub fn accept_client_values<N: Into<String>>(
        mut self,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let names = names.into_iter().map(Into::into);
        self.0.accepted.client_values.extend(names);
        self
    }

    /// Keeps the conversations here. Without a store each run starts with an empty session that has the id of the conversation.
    ///
    /// The id of a conversation is no proof that it belongs to the caller. A server for several people needs
    /// [`isolate_by`](super::A2AServerBuilder::isolate_by) too.
    pub fn sessions(mut self, store: Arc<dyn SessionStore>) -> Self {
        self.0.sessions.store = Some(store);
        self
    }

    /// Makes the events of the answer. Without this setting it is an [`ArtifactWriter`].
    pub fn events<W: EventWriter + 'static>(
        mut self,
        writer: impl Fn() -> W + Send + Sync + 'static,
    ) -> Self {
        self.0.writer = Arc::new(move || Box::new(writer()));
        self
    }

    /// Tells a caller why the agent failed. The text can have secrets of this program, for example an address or a part of a
    /// request. Without this setting a caller gets a general text, and the log has the reason.
    pub fn tell_errors(mut self) -> Self {
        self.0.tells_errors = true;
        self
    }

    /// Makes the executor.
    ///
    /// # Errors
    ///
    /// - A name that a caller may set belongs to the framework.
    /// - The agent remembers something itself, see [`Agent::state_ids`]. Then all callers would share it. For a workflow use an own
    ///   [`AgentExecutor`](crate::server::AgentExecutor) that builds a new one for each task.
    pub fn build(self) -> Result<A2AExecutor> {
        if self.0.agent.keeps_state() {
            let text = "This agent, or an agent behind one of its tools, keeps the state of its conversation itself. All callers of the \
                        server would share it.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        self.0.accepted.check()?;
        Ok(A2AExecutor::new(self.0))
    }
}
