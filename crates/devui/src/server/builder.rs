//! Puts a server together.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_framework_core::telemetry::{Enable, Telemetry, features, mark_feature_used};
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, Environment, Secret};
use agent_framework_hosting::web::WebLimits;
use agent_framework_workflows::Workflow;

use super::{Mode, Server, Site};
use crate::access::{Access, SignIn};
use crate::deploy::Deployments;
use crate::entity::{Entity, EntityLoader, Registry};
use crate::listen::Place;
use crate::proxy::OpenAiProxy;
use crate::run::Runner;

/// Describes a server for the screen, with the agents and workflows of your program.
///
/// ```no_run
/// # async fn example(agent: agent_framework_agent::ChatAgent) -> agent_framework_core::types::Result<()> {
/// use agent_framework_devui::DevUi;
///
/// DevUi::new().agent(agent).open_browser(true).build()?.serve_until_ctrl_c().await
/// # }
/// ```
#[derive(Debug)]
#[must_use]
pub struct DevUi {
    entities: Vec<Entity>,
    folder: Option<PathBuf>,
    loader: Option<Loader>,
    host: String,
    port: u16,
    mode: Mode,
    sign_in: SignIn,
    origins: Vec<String>,
    environment: Environment,
    proxy: Option<OpenAiProxy>,
    deployments: Deployments,
    limits: WebLimits,
    has_screen: bool,
    opens_browser: bool,
    instrumentation: bool,
}

struct Loader(Arc<dyn EntityLoader>);

impl std::fmt::Debug for Loader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Loader")
    }
}

impl Default for DevUi {
    fn default() -> Self {
        Self {
            entities: Vec::new(),
            folder: None,
            loader: None,
            host: "127.0.0.1".to_owned(),
            port: 8080,
            mode: Mode::Developer,
            sign_in: SignIn::Automatic,
            origins: Vec::new(),
            environment: Environment::process(),
            proxy: None,
            deployments: Deployments::default(),
            limits: WebLimits::default(),
            has_screen: true,
            opens_browser: false,
            instrumentation: false,
        }
    }
}

impl DevUi {
    /// A server for a developer on `127.0.0.1:8080`, without entities.
    pub fn new() -> Self {
        Self::default()
    }

    /// Shows an agent.
    pub fn agent<A: Agent + 'static>(self, agent: A) -> Self {
        self.entity(Entity::agent(agent))
    }

    /// Shows an agent that the program uses too.
    pub fn shared_agent(self, agent: Arc<dyn Agent>) -> Self {
        self.entity(Entity::shared_agent(agent))
    }

    /// Shows a workflow.
    pub fn workflow(self, workflow: Workflow) -> Self {
        self.entity(Entity::workflow(workflow))
    }

    /// Shows an agent or a workflow with more facts, for example with an id that stays the same.
    pub fn entity(mut self, entity: Entity) -> Self {
        self.entities.push(entity);
        self
    }

    /// Shows the definitions of a folder too. The loader turns a file into an entity at its first use.
    pub fn folder(mut self, folder: impl AsRef<Path>, loader: impl EntityLoader + 'static) -> Self {
        self.folder = Some(folder.as_ref().to_owned());
        self.loader = Some(Loader(Arc::new(loader)));
        self
    }

    /// Listens on another address. An address that other computers reach needs a token of the program.
    pub fn host(mut self, host: impl Into<String>) -> Self {
        self.host = host.into();
        self
    }

    /// Listens on another port.
    pub fn port(mut self, port: u16) -> Self {
        self.port = port;
        self
    }

    /// Says who sits at the screen.
    pub fn mode(mut self, mode: Mode) -> Self {
        self.mode = mode;
        self
    }

    /// Each request needs this token.
    pub fn token(self, token: impl Into<Secret>) -> Self {
        self.sign_in(SignIn::Token(token.into()))
    }

    /// Says how a caller signs in.
    pub fn sign_in(mut self, sign_in: SignIn) -> Self {
        self.sign_in = sign_in;
        self
    }

    /// Lets pages of these addresses use the server, for example `http://localhost:5173`. `*` means all pages.
    pub fn origins<T: Into<String>>(mut self, origins: impl IntoIterator<Item = T>) -> Self {
        self.origins = origins.into_iter().map(Into::into).collect();
        self
    }

    /// Reads the token and the key of `OpenAI` from here and not from the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Uses this way to the service of `OpenAI`. The default reads `OPENAI_API_KEY`.
    pub fn openai(mut self, proxy: OpenAiProxy) -> Self {
        self.proxy = Some(proxy);
        self
    }

    /// Makes the deployments in another way.
    pub fn deployments(mut self, deployments: Deployments) -> Self {
        self.deployments = deployments;
        self
    }

    /// The limits for a request.
    pub fn limits(mut self, limits: WebLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Gives only the interface for programs.
    pub fn without_screen(mut self) -> Self {
        self.has_screen = false;
        self
    }

    /// Opens the screen in the browser when the server is ready.
    pub fn open_browser(mut self, opens: bool) -> Self {
        self.opens_browser = opens;
        self
    }

    /// Writes also the messages and the values of tools into the traces of this process.
    pub fn instrumentation(mut self, is_on: bool) -> Self {
        self.instrumentation = is_on;
        self
    }

    /// Checks everything. The server does not listen yet.
    ///
    /// # Errors
    ///
    /// The address is not valid, an address for other computers has no token, two entities have the same id, or the folder cannot be
    /// read.
    pub fn build(self) -> Result<Server> {
        Place::check(&self.host, self.port)?;
        let access = Access::new(&self.host, self.sign_in, &self.environment)?;
        let registry = match (&self.folder, self.loader) {
            (Some(folder), Some(loader)) => Registry::from_folder(folder, loader.0)?,
            _ => Registry::new(),
        };
        for entity in self.entities {
            registry.add(entity)?;
        }
        let proxy = match self.proxy {
            Some(proxy) => Some(proxy),
            None => OpenAiProxy::from_environment(&self.environment)?,
        };
        if self.instrumentation {
            Telemetry::process().enable(Enable::sensitive());
        }
        mark_feature_used(features::DEVUI);
        let runner = Runner {
            registry,
            shows_errors: self.mode == Mode::Developer,
            ..Runner::default()
        };
        let access = Arc::new(access.with_origins(self.origins));
        let place = Place {
            access: Arc::clone(&access),
            port: self.port,
            opens_browser: self.opens_browser,
        };
        let site = Site {
            runner: Arc::new(runner),
            access,
            mode: self.mode,
            proxy,
            deployments: self.deployments,
            limits: self.limits,
            has_screen: self.has_screen && cfg!(feature = "ui"),
        };
        Ok(Server::new(site, place))
    }
}
