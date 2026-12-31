//! The host for an agent.

use std::fmt;
use std::sync::Arc;

use agent_framework_a2a::protocol::AgentCard;
use agent_framework_a2a::server::TaskStore;
use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::Result;
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{
    AgentSource, FoundryServer, FoundrySessions, HostConfig, LocalStateStores, Protocol,
    SessionStores, StateStores,
};
use agent_framework_hosting::Turns;

use crate::install::{Parts, no_state};
use crate::request::HostedA2ARequest;
use crate::shared::{AgentJob, Job};

/// The store of the host also has the sessions of other protocols. This start of a name keeps them apart.
const OWN_NAMES: &str = "a2a/";

/// Hosts an agent with the A2A protocol in Microsoft Foundry.
///
/// ```no_run
/// use std::sync::Arc;
///
/// use agent_framework_a2a::protocol::AgentCard;
/// use agent_framework_agent::ChatAgent;
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{AgentSource, FoundryServer, StateStores};
/// use agent_framework_foundry_hosting_a2a::A2AHost;
///
/// async fn serve(agent: ChatAgent, card: AgentCard, state: Arc<dyn StateStores>) -> Result<()> {
///     let host = A2AHost::new(AgentSource::new(agent)?, card).state(state);
///     FoundryServer::from_environment()?.with(host)?.run().await
/// }
/// ```
///
/// The card belongs to the program, because its address depends on the deployment. The host checks each message and each answer against
/// its types of parts. A card with push notifications or with another card after a sign-in is refused.
///
/// One conversation has one turn at a time, and a second message is refused at once. A caller that leaves does not stop its task.
#[must_use = "a host does nothing before a server has it"]
pub struct A2AHost {
    agent: AgentSource<HostedA2ARequest>,
    card: AgentCard,
    state: Option<Arc<dyn StateStores>>,
    sessions: Option<Arc<dyn SessionStores>>,
    tasks: Option<Arc<dyn TaskStore>>,
    consents: ConsentOrigins,
    telemetry: Telemetry,
}

impl fmt::Debug for A2AHost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("A2AHost")
            .field("agent", &self.agent)
            .field("card", &self.card.name)
            .finish_non_exhaustive()
    }
}

impl A2AHost {
    /// A host for this agent, with its card.
    pub fn new(agent: AgentSource<HostedA2ARequest>, card: AgentCard) -> Self {
        Self {
            agent,
            card,
            state: None,
            sessions: None,
            tasks: None,
            consents: ConsentOrigins::default(),
            telemetry: Telemetry::process().clone(),
        }
    }

    /// Keeps the tasks and the sessions in these state stores. In the service the host needs them. Without them, the host keeps the
    /// sessions in files on your own machine, and the tasks in memory.
    ///
    /// Several containers can share the stores: only one of them goes on with a task that waited.
    pub fn state(mut self, stores: Arc<dyn StateStores>) -> Self {
        self.state = Some(stores);
        self
    }

    /// Keeps the sessions in stores of the program. Their keys are the names of the conversations, without a name of the protocol.
    pub fn sessions(mut self, stores: Arc<dyn SessionStores>) -> Self {
        self.sessions = Some(stores);
        self
    }

    /// Keeps the tasks in a store of the program. It sees each id with a hash of the owner in front.
    ///
    /// Such a store cannot say who wrote a task last. So when several containers share it, send all messages of a task to the same one.
    pub fn task_store(mut self, store: Arc<dyn TaskStore>) -> Self {
        self.tasks = Some(store);
        self
    }

    /// The places of the pages for a consent. A turn that asks for a consent at another place fails.
    pub fn consent_origins(mut self, origins: ConsentOrigins) -> Self {
        self.consents = origins;
        self
    }

    /// Other switches than the ones of the process. They say whether the text of an error can be in the log.
    pub fn telemetry(mut self, telemetry: Telemetry) -> Self {
        self.telemetry = telemetry;
        self
    }
}

impl Protocol for A2AHost {
    fn install(self, server: FoundryServer) -> Result<FoundryServer> {
        let server = server.serve_agent("A2A", &self.agent)?;
        let (sessions, names) = if let Some(sessions) = self.sessions {
            (sessions, "")
        } else {
            let config = server.config().now();
            (sessions(self.state.clone(), &config)?, OWN_NAMES)
        };
        let job = Job::Agent(AgentJob {
            agent: self.agent,
            sessions,
            names,
            consents: self.consents,
            turns: Turns::default(),
        });
        let parts = Parts {
            card: self.card,
            state: self.state,
            tasks: self.tasks,
            telemetry: self.telemetry,
        };
        parts.install(server, job)
    }
}

fn sessions(
    state: Option<Arc<dyn StateStores>>,
    config: &HostConfig,
) -> Result<Arc<dyn SessionStores>> {
    let state = match state {
        Some(state) => state,
        None if config.is_hosted => return Err(no_state()),
        None => Arc::new(LocalStateStores::of(config)),
    };
    Ok(Arc::new(FoundrySessions::new(state)))
}
