//! The settings that the host for an agent and the one for a workflow share.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_foundry::toolbox::{ConsentOrigins, FoundryToolbox, ToolboxSet};
use agent_framework_foundry_hosting::{
    FoundryServer, FoundrySessions, LiveConfig, LocalStateStores, OpenTurns, SessionStores,
    StateStores,
};
use agent_framework_hosting::Turns;
use agent_framework_hosting::web::WebLimits;
use futures_util::future::join_all;

use crate::server::{Handler, Server, Settings, routes};
use crate::store::{FileResponses, ResponseStore};

const HISTORY: usize = 100;
const HISTORY_NAME: &str = "DEFAULT_FETCH_HISTORY_ITEM_COUNT";
const GRACE: Duration = Duration::from_secs(10);

pub(crate) struct Common {
    pub(crate) prefix: String,
    pub(crate) responses: Option<Arc<dyn ResponseStore>>,
    pub(crate) state: Option<Arc<dyn StateStores>>,
    pub(crate) consents: ConsentOrigins,
    pub(crate) toolboxes: ToolboxSet,
    pub(crate) limits: WebLimits,
    pub(crate) telemetry: Telemetry,
    pub(crate) history: Option<usize>,
    pub(crate) grace: Duration,
    pub(crate) silence: Option<Duration>,
}

impl fmt::Debug for Common {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Common")
            .field("prefix", &self.prefix)
            .finish_non_exhaustive()
    }
}

impl Default for Common {
    fn default() -> Self {
        Self {
            prefix: String::new(),
            responses: None,
            state: None,
            consents: ConsentOrigins::default(),
            toolboxes: ToolboxSet::default(),
            limits: WebLimits::default(),
            telemetry: Telemetry::process().clone(),
            history: None,
            grace: GRACE,
            silence: None,
        }
    }
}

fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text.into())
}

impl Common {
    /// The state store of the program, or files on your own machine.
    pub(crate) fn state(&self, config: &LiveConfig) -> Result<Arc<dyn StateStores>> {
        let config = config.now();
        match &self.state {
            Some(state) => Ok(Arc::clone(state)),
            None if config.is_hosted => Err(wrong(
                "A host in the service needs the state store of the project. Give it with `state`.",
            )),
            None => Ok(Arc::new(LocalStateStores::of(&config))),
        }
    }

    pub(crate) fn sessions(&self, config: &LiveConfig) -> Result<Arc<dyn SessionStores>> {
        Ok(Arc::new(FoundrySessions::new(self.state(config)?)))
    }

    fn history(&self, config: &LiveConfig) -> Result<usize> {
        if let Some(count) = self.history {
            return Ok(count);
        }
        let Some(value) = config.variable(HISTORY_NAME) else {
            return Ok(HISTORY);
        };
        let count = value.trim().parse().ok().filter(|count| *count > 0);
        count.ok_or_else(|| wrong(format!("{HISTORY_NAME} must be a positive integer.")))
    }

    pub(crate) fn install(
        self,
        server: FoundryServer,
        handler: Arc<dyn Handler>,
    ) -> Result<FoundryServer> {
        let config = server.config().clone();
        let history = self.history(&config)?;
        let now = config.now();
        let store = match self.responses {
            Some(store) => store,
            None if now.is_hosted => {
                return Err(wrong(
                    "A host in the service needs the response store of the project. Give it with `responses`.",
                ));
            }
            None => Arc::new(FileResponses::of(&now)),
        };
        let settings = Settings {
            limits: self.limits,
            telemetry: self.telemetry,
            consents: self.consents,
            toolboxes: self.toolboxes.clone(),
            history,
            grace: self.grace,
            silence: self.silence.or(now.silence),
        };
        let grace = settings.grace;
        let all = Arc::new(Server {
            config,
            handler,
            store,
            settings,
            stopping: server.stopping().clone(),
            records: Arc::default(),
            open: OpenTurns::default(),
            turns: Turns::default(),
        });
        let open = Arc::clone(&all);
        let server = server.with_routes(routes(all, &self.prefix));
        let toolboxes = self.toolboxes;
        Ok(server.on_drain(move || async move {
            open.open.finish(grace).await;
            let closes = toolboxes.toolboxes().iter().map(FoundryToolbox::close);
            join_all(closes).await;
            Ok(())
        }))
    }
}

/// The functions of a builder that both hosts have.
macro_rules! settings {
    ($host:ident) => {
        impl $host {
            /// Puts the routes below this path, for example `/v1`.
            pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
                self.common.prefix = prefix.into();
                self
            }

            /// Keeps the answers in this store. Without it, the host uses files on your own machine. In the service it needs one, for
            /// example [`ServiceResponses`](crate::ServiceResponses).
            pub fn responses(mut self, store: Arc<dyn ResponseStore>) -> Self {
                self.common.responses = Some(store);
                self
            }

            /// Keeps the state in these stores. Without them, the host uses files on your own machine. In the service it needs them.
            pub fn state(mut self, stores: Arc<dyn StateStores>) -> Self {
                self.common.state = Some(stores);
                self
            }

            /// The places of the pages for a consent. A turn that asks for a consent at another place fails.
            pub fn consent_origins(
                mut self,
                origins: agent_framework_foundry::toolbox::ConsentOrigins,
            ) -> Self {
                self.common.consents = origins;
                self
            }

            /// The toolboxes that the agents use. The host ends their connections for a request after its answer, and all of them when the
            /// server ends. Give the same toolboxes to the agents.
            pub fn toolboxes(
                mut self,
                toolboxes: agent_framework_foundry::toolbox::ToolboxSet,
            ) -> Self {
                self.common.toolboxes = toolboxes;
                self
            }

            /// The most bytes of a body. The default is 20 MiB.
            pub fn largest_body(mut self, bytes: usize) -> Self {
                self.common.limits.body = bytes;
                self
            }

            /// How long the open answers can finish when the server ends. The default is 10 seconds.
            pub fn shutdown_grace(mut self, time: std::time::Duration) -> Self {
                self.common.grace = time;
                self
            }

            /// How long a stream can be silent before the caller gets a comment. It takes the place of the variable `SSE_KEEPALIVE_INTERVAL`.
            pub fn keep_alive(mut self, time: std::time::Duration) -> Self {
                self.common.silence = Some(time);
                self
            }

            /// Other switches than the ones of the process. They say whether the text of an error can be in the log.
            pub fn telemetry(
                mut self,
                telemetry: agent_framework_core::telemetry::Telemetry,
            ) -> Self {
                self.common.telemetry = telemetry;
                self
            }
        }
    };
}
pub(crate) use settings;
