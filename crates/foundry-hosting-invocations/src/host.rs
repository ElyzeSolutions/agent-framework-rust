//! The host for an agent.

use std::fmt;
use std::sync::Arc;

use agent_framework_agent::{SessionKey, SessionStore};
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Agent, BoxFuture};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{
    AgentSource, ExtraFields, FoundryServer, FoundrySessions, LiveConfig, LocalStateStores,
    ParsedAgentRequest, Protocol, SessionStores, StateStores, session_key,
};
use serde_json::Value;

use crate::common::{Common, Settings, install};
use crate::parse::default_turn;
use crate::request::{InvocationRequest, Place};

/// The store of the host also has the sessions of the Responses protocol. This start of a name keeps the two apart.
const OWN_NAMES: &str = "invocations/";

type Parse =
    dyn Fn(Arc<InvocationRequest>) -> BoxFuture<'static, Result<ParsedAgentRequest>> + Send + Sync;

/// Hosts an agent with the Invocations protocol of Microsoft Foundry.
///
/// ```no_run
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{AgentSource, FoundryServer};
/// use agent_framework_foundry_hosting_invocations::InvocationsHost;
///
/// async fn serve(agent: ChatAgent) -> Result<()> {
///     let host = InvocationsHost::new(AgentSource::new(agent)?);
///     FoundryServer::from_environment()?.with(host)?.run().await
/// }
/// ```
///
/// Each session belongs to the user and the sandbox that the service names. One session has one turn at a time, and a second request
/// is refused at once. A caller that leaves stops its run, and the session keeps what the run did.
#[must_use = "a host does nothing before a server has it"]
pub struct InvocationsHost {
    agent: AgentSource<InvocationRequest>,
    parse: Option<Arc<Parse>>,
    extra: ExtraFields,
    sessions: Option<Arc<dyn SessionStores>>,
    state: Option<Arc<dyn StateStores>>,
    settings: Settings,
}

impl fmt::Debug for InvocationsHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InvocationsHost")
            .field("agent", &self.agent)
            .field("has_parser", &self.parse.is_some())
            .finish_non_exhaustive()
    }
}

impl InvocationsHost {
    /// A host for this agent.
    pub fn new(agent: AgentSource<InvocationRequest>) -> Self {
        Self {
            agent,
            parse: None,
            extra: ExtraFields::default(),
            sessions: None,
            state: None,
            settings: Settings::default(),
        }
    }

    /// Reads the requests with a function of the program. It takes the place of the default form.
    ///
    /// An answer to an approval is a content of the type `function_approval_response`. The host uses only its id and the decision, and
    /// takes the call from the session. A result of a tool that the caller ran has the `call_id` of the call. Without
    /// [`stream`](ParsedAgentRequest::stream) the answer is whole.
    ///
    /// An [`InvalidHostedRequest`](agent_framework_foundry_hosting::InvalidHostedRequest) goes to the caller, and each other error only
    /// into the log.
    pub fn parse_input<F>(
        mut self,
        parse: impl Fn(Arc<InvocationRequest>) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<ParsedAgentRequest>> + Send + 'static,
    {
        self.parse = Some(Arc::new(move |request| Box::pin(parse(request))));
        self
    }

    /// What happens with fields that the default form does not know. A parser of the program does not use it.
    pub fn extra_fields(mut self, rule: ExtraFields) -> Self {
        self.extra = rule;
        self
    }

    /// Keeps the sessions in these state stores. Without them, the host uses files on your own machine. In the service it needs them.
    pub fn state(mut self, stores: Arc<dyn StateStores>) -> Self {
        self.state = Some(stores);
        self
    }

    /// Keeps the sessions in stores of the program. Their keys are the ids of the sessions, without a name of the protocol.
    pub fn sessions(mut self, stores: Arc<dyn SessionStores>) -> Self {
        self.sessions = Some(stores);
        self
    }

    /// The places of the pages for a consent. A turn that asks for a consent at another place fails.
    pub fn consent_origins(mut self, origins: ConsentOrigins) -> Self {
        self.settings.consents = origins;
        self
    }

    /// The description of the API for `GET /invocations/docs/openapi.json`.
    pub fn openapi(mut self, description: Value) -> Self {
        self.settings.openapi = Some(description);
        self
    }

    /// The most bytes of a body. The default is 20 MiB.
    pub fn largest_body(mut self, bytes: usize) -> Self {
        self.settings.limits.body = bytes;
        self
    }

    /// Other switches than the ones of the process. They say whether the text of an error can be in the log.
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.settings.telemetry = telemetry;
        self
    }
}

impl Protocol for InvocationsHost {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        if let Some(agent) = self.agent.shared() {
            check_agent(agent.as_ref()).map_err(wrong)?;
        }
        let server = server.serve_agent("Invocations", &self.agent)?;
        let config = server.config().clone();
        let (sessions, names) = match (self.sessions, self.state) {
            (Some(sessions), _) => (sessions, ""),
            (None, state) => {
                let state = default_state(state, &config)?;
                let sessions: Arc<dyn SessionStores> = Arc::new(FoundrySessions::new(state));
                (sessions, OWN_NAMES)
            }
        };
        let host = Host {
            common: Common::new(config, self.settings),
            agent: self.agent,
            parse: self.parse,
            extra: self.extra,
            sessions,
            names,
        };
        Ok(install(server, host))
    }
}

/// The store of the program. Without one, files on your own machine.
pub(crate) fn default_state(
    state: Option<Arc<dyn StateStores>>,
    config: &LiveConfig,
) -> Result<Arc<dyn StateStores>> {
    let config = config.now();
    match state {
        Some(state) => Ok(state),
        None if config.is_hosted => Err(wrong(
            "A host in the service needs the state store of the project. Give it with `state`.",
        )),
        None => Ok(Arc::new(LocalStateStores::of(&config))),
    }
}

pub(crate) fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

/// This protocol has no way to ask for the end of work in the background.
pub(crate) fn check_agent(agent: &dyn Agent) -> Result<(), &'static str> {
    let setup = agent.setup();
    if setup.is_some_and(|setup| is_background(&setup.options.extra)) {
        return Err(
            "Invocations agent hosting does not support background execution; remove `background: true` from the agent's options.",
        );
    }
    Ok(())
}

pub(crate) fn is_background(extra: &agent_framework_core::types::JsonMap) -> bool {
    extra.get("background") == Some(&Value::Bool(true))
}

/// What all requests share.
pub(crate) struct Host {
    pub(crate) common: Common,
    pub(crate) agent: AgentSource<InvocationRequest>,
    parse: Option<Arc<Parse>>,
    extra: ExtraFields,
    sessions: Arc<dyn SessionStores>,
    names: &'static str,
}

impl Host {
    pub(crate) async fn read(
        &self,
        request: &Arc<InvocationRequest>,
    ) -> Result<ParsedAgentRequest> {
        match &self.parse {
            Some(parse) => parse(Arc::clone(request)).await,
            None => default_turn(request, self.extra),
        }
    }

    /// Only a parser of the program can read the result of a tool.
    pub(crate) fn takes_results(&self) -> bool {
        self.parse.is_some()
    }

    pub(crate) fn store(
        &self,
        place: &Place,
        request: &InvocationRequest,
    ) -> Result<(Arc<dyn SessionStore>, SessionKey)> {
        let scope = place.scope.as_ref();
        let key = session_key(scope, &format!("{}{}", self.names, place.id))?;
        Ok((self.sessions.for_request(scope, &request.context), key))
    }
}
