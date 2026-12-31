//! An agent that can make surfaces.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, ChatOptions, HostNote, OwnState, RunRequest,
    Session, StateId, StopToken, Tool,
};
use futures_util::StreamExt as _;

use super::generate::{Surfaces, listed_tool};
use super::history::{add_context, without_open_calls};
use super::{A2ui, A2uiContext};
use crate::RunFacts;
use crate::run::Watch;

/// An agent with a tool for surfaces, see [`A2ui`].
///
/// Give it to an [`AgUiAgent`](crate::AgUiAgent) to have surfaces in each run. The tool runs like all tools of the agent: its limits,
/// its middleware and its approvals count for it too. The agent inside must run the tools of a request. An agent on another machine
/// does not do that.
///
/// The updates of a run have the surface while it arrives. The final answer has only the call of the agent and its result.
///
/// The components of the client come from the first of these places: an [`A2uiContext`] in the values of the run, the request of the
/// client, [`A2ui::context`].
#[derive(Clone)]
pub struct A2uiAgent {
    agent: Arc<dyn Agent>,
    settings: A2ui,
}

impl fmt::Debug for A2uiAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("A2uiAgent")
            .field("agent", self.agent.info())
            .field("settings", &self.settings)
            .finish()
    }
}

impl A2uiAgent {
    /// Puts surfaces around an agent.
    #[must_use]
    pub fn new(agent: Arc<dyn Agent>, settings: A2ui) -> Self {
        Self { agent, settings }
    }

    /// The agent inside.
    #[must_use]
    pub fn agent(&self) -> &Arc<dyn Agent> {
        &self.agent
    }

    fn context_of(&self, request: &RunRequest) -> A2uiContext {
        if let Some(context) = request.values.get::<A2uiContext>() {
            return context.clone();
        }
        // A client that sends no components has none. The ones of the program could be old.
        let facts = request.values.get::<RunFacts>();
        facts.map_or_else(
            || self.settings.context.clone(),
            |facts| A2uiContext::from_entries(&facts.context),
        )
    }
}

impl Agent for A2uiAgent {
    fn info(&self) -> &AgentInfo {
        self.agent.info()
    }

    fn tools(&self) -> Vec<Tool> {
        let mut tools = self.agent.tools();
        tools.push(listed_tool(&self.settings));
        tools
    }

    fn respond(&self, mut request: RunRequest) -> AgentStream {
        let agent = Arc::clone(&self.agent);
        let settings = self.settings.clone();
        let context = self.context_of(&request);
        // A reader that closes this stream must not stop other work under the token of the caller.
        let stop = StopToken::new();
        let caller = std::mem::replace(&mut request.stop, stop.clone());
        let mut stream = AgentStream::generate_with(stop, move |out| async move {
            let mut input = without_open_calls(std::mem::take(&mut request.input));
            add_context(&mut input, &context.prompt());
            request.input = input;
            let surfaces = Surfaces::new(settings, context, out.clone(), &request);
            let name = &surfaces.settings.tool_name;
            request.options.tools.retain(|tool| tool.name() != name);
            request.options.tools.push(surfaces.tool());
            // A workflow refuses middleware. Its surfaces know only the messages of the request.
            if agent.own_state().is_none() {
                request.middleware = request.middleware.with_chat(Watch(surfaces.listen()));
            }
            let mut answer = agent.respond(request);
            while let Some(update) = answer.next().await {
                out.send(update?).await;
            }
            answer.finish().await
        });
        stream.follow(&caller);
        stream
    }

    fn session_keys(&self) -> Vec<String> {
        self.agent.session_keys()
    }

    fn approval_keys(&self) -> Vec<String> {
        self.agent.approval_keys()
    }

    fn provider_keys(&self) -> Vec<String> {
        self.agent.provider_keys()
    }

    fn history_keys(&self) -> Vec<String> {
        self.agent.history_keys()
    }

    fn runs_middleware(&self) -> bool {
        self.agent.runs_middleware()
    }

    fn setup(&self) -> Option<AgentSetup> {
        self.agent.setup()
    }

    fn keeps_state(&self) -> bool {
        self.agent.keeps_state()
    }

    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        self.agent.service_keeps(options)
    }

    fn state_ids(&self) -> Vec<StateId> {
        self.agent.state_ids()
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        self.agent.own_state()
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        self.agent.note(session, note)
    }
}
