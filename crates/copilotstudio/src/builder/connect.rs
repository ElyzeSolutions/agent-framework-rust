//! Opens the connection from settings and a token.

use std::error::Error as StdError;
use std::path::PathBuf;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_transport::{BearerToken, BoxFuture, HttpTransport};
use tokio::sync::Mutex;

use super::{CopilotStudioAgentBuilder, missing};
use crate::{
    AgentType, ConnectionSettings, CopilotClient, PowerPlatformCloud, SignIn, StreamLimits,
    TokenRequest, acquire_token,
};

#[derive(Default)]
pub(super) struct Connect {
    /// Settings in one piece. They win over the single ones.
    settings: Option<ConnectionSettings>,
    single: ConnectionSettings,
    token: Option<Arc<dyn BearerToken>>,
    sign_in: Option<Arc<dyn SignIn>>,
    request: TokenRequest,
    env_file: Option<PathBuf>,
    environment: Environment,
}

/// What a connection needs. A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the
/// environment.
impl CopilotStudioAgentBuilder {
    /// The place of the agent in one piece. The single settings of the place then do not count.
    pub fn settings(mut self, settings: ConnectionSettings) -> Self {
        self.connect.settings = Some(settings);
        self
    }

    /// The id of the Power Platform environment, or `COPILOTSTUDIOAGENT__ENVIRONMENTID`.
    pub fn environment_id(mut self, id: impl Into<String>) -> Self {
        self.connect.single.environment_id = id.into();
        self
    }

    /// The schema name of the agent, or `COPILOTSTUDIOAGENT__SCHEMANAME`.
    pub fn agent_identifier(mut self, name: impl Into<String>) -> Self {
        self.connect.single.agent_identifier = name.into();
        self
    }

    /// The cloud. The default is the public one.
    pub fn cloud(mut self, cloud: PowerPlatformCloud) -> Self {
        self.connect.single.cloud = cloud;
        self
    }

    /// The kind of the agent.
    pub fn agent_type(mut self, agent_type: AgentType) -> Self {
        self.connect.single.agent_type = agent_type;
        self
    }

    /// The connection string that Copilot Studio shows for the agent. Then the agent needs no other setting for its place.
    pub fn direct_connect_url(mut self, url: impl Into<String>) -> Self {
        self.connect.single.direct_connect_url = Some(url.into());
        self
    }

    /// How much and how long the client reads.
    pub fn limits(mut self, limits: StreamLimits) -> Self {
        self.connect.single.limits = limits;
        self
    }

    /// The token of the person. It does not become new, so use it for a short time only.
    pub fn token(self, token: impl Into<Secret>) -> Self {
        let token: Secret = token.into();
        if token.is_empty() {
            return self;
        }
        self.token_provider(Arc::<str>::from(token.expose()))
    }

    /// Gives the token for each request.
    pub fn token_provider(mut self, provider: impl BearerToken + 'static) -> Self {
        self.connect.token = Some(Arc::new(provider));
        self
    }

    /// Signs the person in when there is no token. It needs [`client_id`](Self::client_id) and [`tenant_id`](Self::tenant_id).
    pub fn sign_in(mut self, sign_in: impl SignIn + 'static) -> Self {
        self.connect.sign_in = Some(Arc::new(sign_in));
        self
    }

    /// The id of the app registration for the sign-in, or `COPILOTSTUDIOAGENT__AGENTAPPID`.
    pub fn client_id(mut self, id: impl Into<String>) -> Self {
        self.connect.request.client_id = id.into();
        self
    }

    /// The tenant of the app registration, or `COPILOTSTUDIOAGENT__TENANTID`.
    pub fn tenant_id(mut self, id: impl Into<String>) -> Self {
        self.connect.request.tenant_id = id.into();
        self
    }

    /// The person who signs in, when there are several.
    pub fn username(mut self, name: impl Into<String>) -> Self {
        self.connect.request.username = Some(name.into());
        self
    }

    /// What the token must allow. The default is the API of the chosen cloud.
    pub fn scopes<S: Into<String>>(mut self, scopes: impl IntoIterator<Item = S>) -> Self {
        self.connect.request.scopes = scopes.into_iter().map(Into::into).collect();
        self
    }

    /// A file with lines like `COPILOTSTUDIOAGENT__SCHEMANAME=...`. It wins over the environment.
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.connect.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.connect.environment = environment;
        self
    }
}

impl Connect {
    pub(super) fn open(self) -> Result<CopilotClient> {
        let mut found = Settings::new("COPILOTSTUDIOAGENT__").with_environment(self.environment);
        if let Some(path) = self.env_file {
            found = found.with_env_file(path)?;
        }
        let fill = |value: &mut String, name: &str, what: &str, parameter: &str| -> Result<()> {
            if value.is_empty() {
                *value = found.text(name).ok_or_else(|| {
                    let variable = found.variable(name);
                    missing(&format!(
                        "Copilot Studio {what} is required. Set via '{parameter}' parameter or '{variable}' environment variable."
                    ))
                })?;
            }
            Ok(())
        };
        let settings = if let Some(settings) = self.settings {
            settings
        } else {
            let mut single = self.single;
            if single.direct_connect_url.is_none() {
                let name = "agent identifier/schema name";
                fill(
                    &mut single.environment_id,
                    "environmentid",
                    "environment ID",
                    "environment_id",
                )?;
                fill(
                    &mut single.agent_identifier,
                    "schemaname",
                    name,
                    "agent_identifier",
                )?;
            }
            single
        };
        let token = if let Some(token) = self.token {
            Token::Given(token)
        } else {
            let mut request = self.request;
            fill(
                &mut request.client_id,
                "agentappid",
                "client ID",
                "client_id",
            )?;
            fill(&mut request.tenant_id, "tenantid", "tenant ID", "tenant_id")?;
            if request.scopes.is_empty() {
                request.scopes.push(settings.scope()?);
            }
            let sign_in = self.sign_in.ok_or_else(|| {
                missing("Copilot Studio needs a token. Set `token`, `token_provider` or `sign_in`.")
            })?;
            Token::Person {
                sign_in,
                request,
                turn: Mutex::new(()),
            }
        };
        let transport = HttpTransport::new(&settings.address()?).map_err(|error| {
            let text = "The connection to Copilot Studio cannot be made.";
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        let client = CopilotClient::new(transport.with_token(token));
        Ok(client.with_limits(settings.limits))
    }
}

/// Where the token of each request comes from.
enum Token {
    Given(Arc<dyn BearerToken>),
    Person {
        sign_in: Arc<dyn SignIn>,
        request: TokenRequest,
        /// One question to the person at a time. The next request finds the token of the first one.
        turn: Mutex<()>,
    },
}

impl BearerToken for Token {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn StdError + Send + Sync>>> {
        match self {
            Self::Given(token) => token.token(),
            Self::Person {
                sign_in,
                request,
                turn,
            } => Box::pin(async move {
                let _turn = turn.lock().await;
                let token = acquire_token(sign_in.as_ref(), request).await?;
                Ok(token.expose().into())
            }),
        }
    }
}
