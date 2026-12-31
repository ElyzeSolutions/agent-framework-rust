//! One screen in front of several agent servers.
//!
//! Each server gets a name. The screen shows an agent as `name/agent`, and this server sends each request to the right one. The servers
//! can be written in any language: they need the Responses API and the Conversations API of `OpenAI`.

mod backend;
mod capture;
mod dashboard;
mod forward;
mod recent;
mod routes;
mod spans;

use std::sync::{Arc, PoisonError, RwLock};

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Secret, StopToken};
use agent_framework_hosting::web::WebLimits;
use axum::Router;
use tokio::net::TcpListener;

pub use backend::{Backend, KnownEntity};
pub use capture::{AnswerCapture, EventCapture};
pub use dashboard::Dashboard;
pub use spans::events_of;

use self::forward::Trace;
use self::recent::Recent;
use crate::access::{Access, SignIn};
use crate::listen::Place;

/// The most conversations and responses whose server is known.
const MOST_KNOWN: usize = 4096;
/// The most responses whose trace is known.
const MOST_TRACES: usize = 512;

/// What all routes share.
#[derive(Debug)]
struct Site {
    access: Arc<Access>,
    backends: RwLock<Vec<Arc<Backend>>>,
    conversations: Recent<Arc<Backend>>,
    responses: Recent<Arc<Backend>>,
    traces: Recent<Trace>,
    dashboard: Option<Dashboard>,
    limits: WebLimits,
    has_screen: bool,
}

impl Site {
    fn backends(&self) -> Vec<Arc<Backend>> {
        let all = self.backends.read();
        all.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

/// Describes a server with one screen for several agent servers.
///
/// ```
/// use agent_framework_devui::{Backend, Gather};
///
/// # fn example() -> agent_framework_core::types::Result<()> {
/// let gather = Gather::new()
///     .backend(Backend::new("writers", "http://localhost:8081")?)
///     .backend(Backend::new("editors", "http://localhost:8082")?)
///     .build()?;
/// assert_eq!(gather.address(), "http://127.0.0.1:8080");
/// # Ok(())
/// # }
/// # example().unwrap();
/// ```
#[derive(Debug)]
#[must_use]
pub struct Gather {
    backends: Vec<Backend>,
    host: String,
    port: u16,
    sign_in: SignIn,
    environment: Environment,
    dashboard: Option<Dashboard>,
    limits: WebLimits,
    has_screen: bool,
    opens_browser: bool,
}

impl Default for Gather {
    fn default() -> Self {
        Self {
            backends: Vec::new(),
            host: "127.0.0.1".to_owned(),
            port: 8080,
            sign_in: SignIn::Automatic,
            environment: Environment::process(),
            dashboard: None,
            limits: WebLimits::default(),
            has_screen: true,
            opens_browser: false,
        }
    }
}

impl Gather {
    /// A server on `127.0.0.1:8080`, without agent servers.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an agent server. The first one also gets the requests that name no agent.
    pub fn backend(mut self, backend: Backend) -> Self {
        self.backends.push(backend);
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

    /// Each request needs this token. The agent servers do not get it.
    pub fn token(self, token: impl Into<Secret>) -> Self {
        self.sign_in(SignIn::Token(token.into()))
    }

    /// Says how a caller signs in. Without a token here, the header `Authorization` goes to the agent servers.
    pub fn sign_in(mut self, sign_in: SignIn) -> Self {
        self.sign_in = sign_in;
        self
    }

    /// Reads the token from here and not from the process.
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Reads the traces of the agent servers from an Aspire Dashboard.
    pub fn dashboard(mut self, dashboard: Dashboard) -> Self {
        self.dashboard = Some(dashboard);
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

    /// Checks everything. The server does not listen yet.
    ///
    /// # Errors
    ///
    /// The address is not valid, an address for other computers has no token, or two agent servers have the same name.
    pub fn build(self) -> Result<GatherServer> {
        Place::check(&self.host, self.port)?;
        let access = Access::new(&self.host, self.sign_in, &self.environment)?;
        let access = Arc::new(access);
        let mut backends: Vec<Arc<Backend>> = Vec::new();
        for backend in self.backends {
            if backends.iter().any(|other| other.name == backend.name) {
                let text = format!("Two agent servers have the name '{}'.", backend.name);
                return Err(Error::new(ErrorKind::InvalidValue, text));
            }
            backends.push(Arc::new(backend));
        }
        let place = Place {
            access: Arc::clone(&access),
            port: self.port,
            opens_browser: self.opens_browser,
        };
        let site = Site {
            access,
            backends: RwLock::new(backends),
            conversations: Recent::new(MOST_KNOWN),
            responses: Recent::new(MOST_KNOWN),
            traces: Recent::new(MOST_TRACES),
            dashboard: self.dashboard,
            limits: self.limits,
            has_screen: self.has_screen && cfg!(feature = "ui"),
        };
        Ok(GatherServer {
            site: Arc::new(site),
            place,
        })
    }
}

/// A server for several agent servers that is ready to listen.
#[derive(Debug)]
pub struct GatherServer {
    site: Arc<Site>,
    place: Place,
}

impl GatherServer {
    /// Adds an agent server while this one works, for example when its address was not known before. It takes the place of one with the
    /// same name.
    pub fn add(&self, backend: Backend) {
        let mut all = self
            .site
            .backends
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        let backend = Arc::new(backend);
        match all.iter_mut().find(|other| other.name == backend.name) {
            Some(old) => *old = backend,
            None => all.push(backend),
        }
    }

    /// The routes, for a program with its own server. See [`Server::router`](crate::Server::router).
    pub fn router(&self) -> Router {
        routes::router(Arc::clone(&self.site))
    }

    /// The address for a browser.
    #[must_use]
    pub fn address(&self) -> String {
        self.place.address()
    }

    /// The token, when a caller needs one.
    #[must_use]
    pub fn token(&self) -> Option<&Secret> {
        self.site.access.token()
    }

    /// Listens until the token is stopped.
    ///
    /// # Errors
    ///
    /// The address is not free, or the connection broke.
    pub async fn serve(self, stop: StopToken) -> Result<()> {
        let listener = self.place.bind().await?;
        self.serve_on(listener, stop).await
    }

    /// The same with a listener of the program. It must listen on the address that the server was made for.
    ///
    /// # Errors
    ///
    /// The connection broke.
    pub async fn serve_on(self, listener: TcpListener, stop: StopToken) -> Result<()> {
        let router = self.router();
        self.place.serve(listener, router, stop, || {}).await
    }
}
