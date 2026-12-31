//! The host for an agent.

mod begin;
mod config;
pub(crate) mod decisions;
mod history;
mod input;
mod keep;
mod prepare;
mod provider;
mod publish;
mod session;
mod toolboxes;
mod turn;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{Agent, BoxFuture};
use agent_framework_foundry::toolbox::{FoundryToolbox, ToolboxSet};
use agent_framework_foundry_hosting::{
    AgentSource, ExtraFields, FoundryServer, ParsedAgentRequest, Protocol, SessionStores,
    StateStores,
};

pub use config::{BackgroundSource, HistorySource};

use crate::answer::End;
use crate::common::Common;
use crate::failure::Result as Answered;
use crate::output::Output;
use crate::request::{ResponsesRequest, extra_fields};
use crate::server::{Exchange, Handler, Refusal, Sink};
use crate::store::ResponseStore;
use config::{Configuration, wrong};

type Parse =
    dyn Fn(Arc<ResponsesRequest>) -> BoxFuture<'static, Result<ParsedAgentRequest>> + Send + Sync;

/// Hosts an agent with the Responses protocol of Microsoft Foundry.
///
/// ```no_run
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{AgentSource, FoundryServer};
/// use agent_framework_foundry_hosting_responses::ResponsesHost;
///
/// async fn serve(agent: ChatAgent) -> Result<()> {
///     let host = ResponsesHost::new(AgentSource::new(agent)?);
///     FoundryServer::from_environment()?.with(host)?.run().await
/// }
/// ```
///
/// Each answer belongs to the user that the service names, and each session to the user and the sandbox. A conversation has one turn at a
/// time, and a second request is refused at once. Without `background`, a caller that leaves stops its run.
#[must_use = "a host does nothing before a server has it"]
pub struct ResponsesHost {
    agent: AgentSource<ResponsesRequest>,
    parse: Option<Arc<Parse>>,
    extra: ExtraFields,
    sessions: Option<Arc<dyn SessionStores>>,
    history: HistorySource,
    background: BackgroundSource,
    recovers: bool,
    most_items: Option<usize>,
    offered: ToolboxSet,
    pub(crate) common: Common,
}

impl fmt::Debug for ResponsesHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponsesHost")
            .field("agent", &self.agent)
            .field("history", &self.history)
            .field("background", &self.background)
            .field("has_parser", &self.parse.is_some())
            .finish_non_exhaustive()
    }
}

impl ResponsesHost {
    /// A host for this agent.
    pub fn new(agent: AgentSource<ResponsesRequest>) -> Self {
        Self {
            agent,
            parse: None,
            extra: ExtraFields::default(),
            sessions: None,
            history: HistorySource::default(),
            background: BackgroundSource::default(),
            recovers: false,
            most_items: None,
            offered: ToolboxSet::default(),
            common: Common::default(),
        }
    }

    /// Reads the requests with a function of the program. It takes the place of the default form.
    ///
    /// The answers to approvals are not a part of its messages: the host reads them itself. With a parser, a caller can also send the
    /// result of a tool that it ran.
    ///
    /// An [`InvalidHostedRequest`](agent_framework_foundry_hosting::InvalidHostedRequest) goes to the caller, and each other error only into the log.
    pub fn parse_input<F>(
        mut self,
        parse: impl Fn(Arc<ResponsesRequest>) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<ParsedAgentRequest>> + Send + 'static,
    {
        self.parse = Some(Arc::new(move |request| Box::pin(parse(request))));
        self
    }

    /// What happens with fields that a host without a parser does not read. A parser of the program does not use it.
    pub fn extra_fields(mut self, rule: ExtraFields) -> Self {
        self.extra = rule;
        self
    }

    /// Says who keeps the conversation.
    pub fn history(mut self, source: HistorySource) -> Self {
        self.history = source;
        self
    }

    /// Says who works on an answer in the background.
    pub fn background(mut self, source: BackgroundSource) -> Self {
        self.background = source;
        self
    }

    /// Goes on with an answer in the background after a restart. It needs [`BackgroundSource::InferenceService`].
    ///
    /// The next request for the answer starts it again. Without this, the answer then says that it failed.
    pub fn recover_background(mut self) -> Self {
        self.recovers = true;
        self
    }

    /// How many items of the conversation the model sees. It needs [`HistorySource::Host`]. The default is 100, or the variable
    /// `DEFAULT_FETCH_HISTORY_ITEM_COUNT`.
    pub fn most_history_items(mut self, count: usize) -> Self {
        self.most_items = Some(count);
        self
    }

    /// Keeps the sessions in stores of the program. The keys are the ids of the answers and of the conversations.
    pub fn sessions(mut self, stores: Arc<dyn SessionStores>) -> Self {
        self.sessions = Some(stores);
        self
    }

    /// Gives the agent the tools of these toolboxes in each run.
    ///
    /// Each answer opens them for its own caller, before the agent runs, and ends the connections when it is ready. When a person must
    /// give a consent first, the answer asks for it and the agent does not run. A toolbox that is down is left out, with a line in the
    /// log. Do not give the same toolboxes to the agent. When the agent opens its toolboxes itself, use `toolboxes` and not this method.
    ///
    /// The tools go to the agent in the options of the run. An agent of your own must take them from there.
    pub fn offer_toolboxes(mut self, toolboxes: impl IntoIterator<Item = FoundryToolbox>) -> Self {
        self.offered = ToolboxSet::new(toolboxes);
        self
    }
}

crate::common::settings!(ResponsesHost);

impl Protocol for ResponsesHost {
    fn install(mut self, server: FoundryServer) -> Result<FoundryServer> {
        self.check()?;
        let server = server.serve_agent("Responses", &self.agent)?;
        if let Some(count) = self.most_items {
            self.common.history = Some(count);
        }
        let sessions = match self.sessions.take() {
            Some(sessions) => sessions,
            None => self.common.sessions(server.config())?,
        };
        let host = Host {
            agent: self.agent,
            parse: self.parse,
            extra: self.extra,
            sessions,
            history: self.history,
            background: self.background,
            recovers: self.recovers,
            offered: self.offered,
        };
        self.common.install(server, Arc::new(host))
    }
}

impl ResponsesHost {
    fn check(&self) -> Result<()> {
        let of_service = self.background == BackgroundSource::InferenceService;
        if of_service && self.history != HistorySource::InferenceService {
            return Err(wrong(
                "Provider background requires history_source='inference_service'.",
            ));
        }
        if self.most_items.is_some() && self.history != HistorySource::Host {
            return Err(wrong(
                "max_history_items requires history_source='host_managed'.",
            ));
        }
        if self.most_items == Some(0) {
            return Err(wrong("max_history_items must be greater than zero."));
        }
        if self.recovers && !of_service {
            return Err(wrong(
                "background_recovery=True requires history_source='inference_service' and background_source='inference_service' for \
                 regular agents.",
            ));
        }
        if let Some(agent) = self.agent.shared() {
            Configuration::of(agent.as_ref(), self.history, self.background)
                .map_err(|text| wrong(&text))?;
        }
        Ok(())
    }
}

/// What all turns share.
pub(crate) struct Host {
    agent: AgentSource<ResponsesRequest>,
    parse: Option<Arc<Parse>>,
    extra: ExtraFields,
    sessions: Arc<dyn SessionStores>,
    history: HistorySource,
    background: BackgroundSource,
    recovers: bool,
    offered: ToolboxSet,
}

impl Handler for Host {
    fn check(&self, body: &JsonMap) -> std::result::Result<(), Refusal> {
        let is_default = self.parse.is_none();
        if is_default && self.extra == ExtraFields::Refuse {
            let checked = self.extra.check(extra_fields(body), "Responses");
            checked.map_err(|error| {
                Refusal::wrong("unsupported_parameter", error.message().to_owned())
            })?;
        }
        input::check_items(body.get("input"), is_default)?;
        Ok(())
    }

    fn can_resume(&self) -> bool {
        self.recovers
    }

    fn turn<'a>(
        &'a self,
        exchange: &'a Exchange,
        output: &'a mut Output,
        sink: &'a Sink,
    ) -> BoxFuture<'a, Answered<End>> {
        Box::pin(turn::turn(self, exchange, output, sink))
    }
}

fn keys_of_history(agent: &dyn Agent) -> Vec<String> {
    let mut keys = agent.history_keys();
    keys.push(agent_framework_core::keys::HISTORY.to_owned());
    keys
}
