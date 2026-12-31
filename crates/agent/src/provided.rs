//! Context providers around any agent.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ContentKind, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{
    Agent, AgentInfo, AgentSetup, AgentStream, BoxFuture, ChatOptions, ContextProvider, HostNote,
    OwnState, RunRequest, Session, StateId, StreamWatch, Tool, Turn,
};

use crate::providers::with_additions;
use crate::{HistoryMode, Providers, RunEnd};

/// Gives context providers to an agent that takes none itself, for example a workflow.
///
/// The messages of the providers go to the agent as a part of its input, before the messages of the caller. The instructions, the tools and
/// the middleware of the providers go with the request, and the agent decides what it does with them. Middleware for an agent that cannot
/// run it is an error, see [`runs_middleware`](Agent::runs_middleware).
///
/// Such an agent cannot see where a message comes from. So calls and results of tools, and questions and decisions about approvals, are left
/// out of the messages of a provider: only the caller can answer a question.
///
/// Give a [`ChatAgent`](crate::ChatAgent) its providers with its own builder. It keeps the messages of providers apart from the input, also
/// in the history.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use agent_framework_agent::ProvidedAgent;
/// # use agent_framework_core::{Agent, ContextProvider, types::Result};
/// # fn wrap(workflow: Arc<dyn Agent>, memory: Arc<dyn ContextProvider>) -> Result<ProvidedAgent> {
/// ProvidedAgent::new(workflow, vec![memory])
/// # }
/// ```
#[derive(Clone)]
pub struct ProvidedAgent {
    next: Arc<dyn Agent>,
    providers: Providers,
}

impl ProvidedAgent {
    /// Puts these providers around an agent. Before the run they work in this order, after a good run in the reverse order.
    ///
    /// # Errors
    ///
    /// - A provider is a history. Its old messages would be new input, and an old decision about an approval would count again.
    /// - An id is empty, or two providers have the same id.
    pub fn new(next: Arc<dyn Agent>, providers: Vec<Arc<dyn ContextProvider>>) -> Result<Self> {
        let providers = Providers::new(providers)?;
        if let Some(history) = providers.histories().next() {
            let text = format!(
                "The history '{}' cannot be around an agent. Give it to the agent itself.",
                history.store.id()
            );
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        Ok(Self { next, providers })
    }
}

impl Agent for ProvidedAgent {
    fn info(&self) -> &AgentInfo {
        self.next.info()
    }

    fn tools(&self) -> Vec<Tool> {
        self.next.tools()
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        let agent = self.clone();
        let stop = request.stop.clone();
        let mut stream = AgentStream::from_future(agent.start(request));
        stream.follow(&stop);
        stream
    }

    fn session_keys(&self) -> Vec<String> {
        self.next.session_keys()
    }

    fn approval_keys(&self) -> Vec<String> {
        self.next.approval_keys()
    }

    fn provider_keys(&self) -> Vec<String> {
        [self.next.provider_keys(), self.providers.keys()].concat()
    }

    fn own_state(&self) -> Option<&dyn OwnState> {
        self.next.own_state()
    }

    /// The providers around the agent are no histories, see [`ProvidedAgent::new`]. So this is all.
    fn setup(&self) -> Option<AgentSetup> {
        self.next.setup()
    }

    fn runs_middleware(&self) -> bool {
        self.next.runs_middleware()
    }

    fn state_ids(&self) -> Vec<StateId> {
        let mut all = self.next.state_ids();
        all.extend(self.providers.state_ids());
        all
    }

    fn keeps_state(&self) -> bool {
        self.next.keeps_state() || !self.providers.state_ids().is_empty()
    }

    fn service_keeps(&self, options: &ChatOptions) -> Option<bool> {
        self.next.service_keeps(options)
    }

    fn history_keys(&self) -> Vec<String> {
        self.next.history_keys()
    }

    fn note(&self, session: &Session, note: HostNote<'_>) -> Result<()> {
        self.next.note(session, note)?;
        self.providers.note(session, note)
    }
}

impl ProvidedAgent {
    /// Asks the providers, and starts the agent with what they added.
    async fn start(self, mut request: RunRequest) -> Result<AgentStream> {
        let mut turn = Turn::default();
        turn.agent = self.info().clone();
        // Without a session of the caller, the providers get one that is lost after the run. The agent knows then that there is none.
        turn.session = request.session.clone().unwrap_or_default();
        turn.options = request.options.clone();
        turn.input = std::mem::take(&mut request.input);
        turn.values = request.values.clone();
        turn.continues = request.options.conversation_id.is_some()
            || request.options.continuation_token.is_some();
        self.providers
            .before_run(&mut turn, HistoryMode::AtEnd)
            .await?;
        self.context_ready(&mut turn)?;

        let context = turn.context().iter().flat_map(|(_, messages)| messages);
        let mut input: Vec<_> = context.filter_map(without_decisions).collect();
        input.extend(turn.input.iter().cloned());
        request.input = input;
        request.options = with_additions(&request.options, &mut turn);
        let middleware = turn.take_middleware();
        // It can protect something, so a run without it must not start.
        if !(middleware.is_empty() || self.next.runs_middleware()) {
            let text = "The agent has no place for the middleware of a context provider. Its model and its tools run in another place.";
            return Err(Error::new(ErrorKind::Middleware, text));
        }
        request.middleware.extend(middleware);
        let watch = AfterRun {
            providers: self.providers,
            turn: Some(turn),
        };
        Ok(self.next.respond(request).watch(watch))
    }

    fn context_ready(&self, turn: &mut Turn) -> Result<()> {
        let list = self.providers.transcript(turn).for_call();
        self.providers.context_ready(turn, &list)
    }
}

/// The message of a provider without the parts that only a model, a tool or the caller may write. None: nothing is left.
fn without_decisions(message: &Message) -> Option<Message> {
    let is_allowed = |kind: &ContentKind| {
        !matches!(
            kind,
            ContentKind::FunctionCall(_)
                | ContentKind::FunctionResult(_)
                | ContentKind::ApprovalRequest(_)
                | ContentKind::ApprovalResponse(_)
        )
    };
    let mut message = message.clone();
    message.contents.retain(|content| is_allowed(&content.kind));
    (!message.contents.is_empty()).then_some(message)
}

/// Tells the providers how the run ended.
struct AfterRun {
    providers: Providers,
    turn: Option<Turn>,
}

impl StreamWatch<AgentResponseUpdate, AgentResponse> for AfterRun {
    fn end(&mut self, end: Result<AgentResponse>) -> BoxFuture<'_, Result<AgentResponse>> {
        Box::pin(async move {
            let Some(turn) = self.turn.take() else {
                return end;
            };
            let answer = match end {
                Ok(answer) => answer,
                Err(error) => {
                    self.providers.run_failed(turn, &error).await;
                    return Err(error);
                }
            };
            let turn = turn.finish(answer);
            let nothing = || Ok(());
            self.providers
                .after_run(&turn, HistoryMode::AtEnd, RunEnd::Run, &nothing)
                .await?;
            Ok(turn.answer)
        })
    }
}

impl fmt::Debug for ProvidedAgent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProvidedAgent")
            .field("info", self.info())
            .finish_non_exhaustive()
    }
}
