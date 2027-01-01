//! The server of a hosted agent: what the service expects from each container, for all protocols.

mod error;
mod layer;
mod lifecycle;
mod served;

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, StopToken};
use agent_framework_hosting::HostResult;
use agent_framework_hosting::web::json;
use axum::Router;
use axum::response::Response;
use axum::routing::get;
use axum::serve::ListenerExt as _;
use http::request::Parts;
use http::{HeaderValue, StatusCode};
use serde_json::json;
use tokio::net::TcpListener;

pub use error::{ErrorSource, error_response};
pub use lifecycle::RestoredSession;

use crate::config::wrong;
use crate::shutdown::{Shutdown, Step};
use crate::{HostConfig, LiveConfig, RequestContext};
use lifecycle::Hooks;
use served::Served;

/// A protocol of the service, for example the one of Responses. It adds its routes and its work at the end to a server.
pub trait Protocol {
    /// Adds this protocol.
    ///
    /// # Errors
    ///
    /// The settings of the protocol do not fit the server.
    fn install(self, server: FoundryServer) -> Result<FoundryServer>;
}

/// The server of a hosted agent.
///
/// It has the route `/readiness`, gives each answer an id, and ends in order when the service stops the container. The agent comes with a
/// [`Protocol`]:
///
/// ```no_run
/// use agent_framework_core::types::Result;
/// use agent_framework_foundry_hosting::{FoundryServer, Protocol};
///
/// async fn serve(protocol: impl Protocol) -> Result<()> {
///     FoundryServer::from_environment()?.with(protocol)?.run().await
/// }
/// ```
///
/// It has no sign-in. In the service only the service reaches the container, and it says in headers who the user is. So never open the
/// port to others.
#[must_use = "a server does nothing before `run` or `serve`"]
pub struct FoundryServer {
    config: LiveConfig,
    stopping: StopToken,
    routes: Router,
    versions: Vec<String>,
    is_ready: Arc<dyn Fn() -> bool + Send + Sync>,
    hooks: Hooks,
    shutdown: Shutdown,
    served: Served,
    address: Option<IpAddr>,
}

impl fmt::Debug for FoundryServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryServer")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl From<HostConfig> for FoundryServer {
    fn from(config: HostConfig) -> Self {
        Self::new(config.into())
    }
}

impl FoundryServer {
    /// A server with these settings.
    pub fn new(config: LiveConfig) -> Self {
        mark_feature_used(features::FOUNDRY_HOSTING);
        let version = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
        Self {
            config,
            stopping: StopToken::new(),
            routes: Router::new(),
            versions: vec![version.to_owned()],
            is_ready: Arc::new(|| true),
            hooks: Hooks::default(),
            shutdown: Shutdown::default(),
            served: Served::default(),
            address: None,
        }
    }

    /// A server with the settings that the service gives in variables.
    ///
    /// # Errors
    ///
    /// A variable has a value that makes no sense.
    pub fn from_environment() -> Result<Self> {
        Ok(Self::new(LiveConfig::read(Environment::process())?))
    }

    /// The settings. A protocol keeps this value and asks it in each request.
    #[must_use]
    pub const fn config(&self) -> &LiveConfig {
        &self.config
    }

    /// Stops when the server begins to end, before it waits for its open requests. A long request can then finish early.
    #[must_use]
    pub const fn stopping(&self) -> &StopToken {
        &self.stopping
    }

    /// Adds a protocol.
    ///
    /// # Errors
    ///
    /// The settings of the protocol do not fit the server.
    pub fn with(self, protocol: impl Protocol) -> Result<Self> {
        protocol.install(self)
    }

    /// The address on which [`run`](Self::run) takes connections. Without this setting it is the own machine only, and all addresses when
    /// the service hosts the agent.
    ///
    /// The server has no sign-in, so open an address to others only when something in front of it checks who calls.
    pub fn with_address(mut self, address: impl Into<IpAddr>) -> Self {
        self.address = Some(address.into());
        self
    }

    /// Adds routes.
    ///
    /// # Panics
    ///
    /// The server has one of the routes already.
    pub fn with_routes(mut self, routes: Router) -> Self {
        self.routes = self.routes.merge(routes);
        self
    }

    /// Adds a name of software to the header `x-platform-server` of each answer, for example `my-agent/1.0`.
    ///
    /// # Errors
    ///
    /// The name is blank, or it cannot be in a header.
    pub fn with_version(mut self, version: &str) -> Result<Self> {
        let version = version.trim();
        if version.is_empty() || HeaderValue::from_str(version).is_err() {
            return Err(wrong("Version segment must not be empty."));
        }
        if self.versions.iter().all(|known| known != version) {
            self.versions.push(version.to_owned());
        }
        Ok(self)
    }

    /// Says whether the server can take requests now. The service asks `/readiness` for it. The function must be fast.
    pub fn with_readiness(mut self, is_ready: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.is_ready = Arc::new(is_ready);
        self
    }

    /// Runs before the service keeps the memory of this process. Close here what cannot go on in a copy, for example connections.
    pub fn before_snapshot<F>(mut self, hook: impl Fn() -> F + Send + Sync + 'static) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        self.hooks.before = Some(Arc::new(move || Box::pin(hook())));
        self
    }

    /// Runs after the service started this process from a kept memory. The settings are the new ones already.
    pub fn after_restore<F>(
        mut self,
        hook: impl Fn(RestoredSession) -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        self.hooks.after = Some(Arc::new(move |session| Box::pin(hook(session))));
        self
    }

    /// Runs at the end, after the open requests and the answers in the background. Several functions run in their order.
    pub fn on_shutdown<F>(mut self, handler: impl FnOnce() -> F + Send + 'static) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        self.shutdown.add(Step::Program, handler);
        self
    }

    /// The same for a protocol: it runs before the functions of the program, and finishes the answers that no request holds.
    pub fn on_drain<F>(mut self, handler: impl FnOnce() -> F + Send + 'static) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        self.shutdown.add(Step::Drain, handler);
        self
    }

    /// Runs as the last step, also when the steps before took too long.
    pub fn on_cleanup<F>(mut self, handler: impl FnOnce() -> F + Send + 'static) -> Self
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        self.shutdown.add(Step::Cleanup, handler);
        self
    }

    fn split(self) -> (Router, Shutdown) {
        let is_ready = self.is_ready;
        let readiness = get(move || {
            let is_ready = is_ready();
            async move { readiness(is_ready) }
        });
        let mut routes = self.routes.route("/readiness", readiness);
        // On your own machine nobody else calls these routes, and each program there could change the settings with them.
        if self.config.now().is_hosted {
            routes = routes.merge(lifecycle::routes(self.config, self.hooks));
        }
        let version = HeaderValue::from_str(&self.versions.join(" "));
        let version = version.unwrap_or_else(|_| HeaderValue::from_static("agent-framework-rust"));
        let around = axum::middleware::from_fn_with_state(version, layer::around);
        (routes.layer(around), self.shutdown)
    }

    /// The routes alone, for a test or for a server of your own. Nobody runs the work at the end then.
    pub fn into_router(self) -> Router {
        self.split().0
    }

    /// The routes for a server of your own, and its end. The future refuses new work, finishes the open answers, and runs the work at
    /// the end, so wait for it before the process ends.
    pub fn into_parts(self) -> (Router, impl Future<Output = ()> + Send + 'static) {
        let limit = self.config.now().shutdown_timeout;
        let stopping = self.stopping.clone();
        let (router, shutdown) = self.split();
        let end = async move {
            stopping.stop("the server ends");
            shutdown.run(limit).await;
        };
        (router, end)
    }

    /// Answers requests until `stop` stops. Then it takes no new ones, finishes the open ones, and runs the work at the end. Each of
    /// these parts ends after the time of [`HostConfig::shutdown_timeout`].
    ///
    /// # Errors
    ///
    /// The server cannot take connections.
    pub async fn serve(self, listener: TcpListener, stop: &StopToken) -> Result<()> {
        let limit = self.config.now().shutdown_timeout;
        let stopping = self.stopping.clone();
        let (router, shutdown) = self.split();
        let (stop, signal) = (stop.clone(), stopping.clone());
        let ends = async move {
            let reason = stop.stopped().await;
            signal.stop(reason);
        };
        // As the Python server does. Without it, Linux can hold a small part of a stream back for 40 ms.
        let listener = listener.tap_io(|socket| {
            let _ = socket.set_nodelay(true);
        });
        let server = axum::serve(listener, router).with_graceful_shutdown(ends);
        let late = async {
            let _ = stopping.stopped().await;
            tokio::time::sleep(limit).await;
        };
        let served = tokio::select! {
            served = async { server.await } => served,
            () = late => {
                tracing::warn!("requests were still open when the server closed");
                Ok(())
            }
        };
        // Also after an error of the listener the answers in the background must end.
        stopping.stop("the server ends");
        shutdown.run(limit).await;
        served.map_err(|error| {
            let text = format!("The server cannot take connections: {error}");
            Error::new(ErrorKind::Agent, text)
        })
    }

    /// Answers requests on the port of the settings until the service stops the container. Outside of the service only this machine can
    /// call it, see [`with_address`](Self::with_address).
    ///
    /// # Errors
    ///
    /// The port is not free, or the server cannot take connections.
    pub async fn run(self) -> Result<()> {
        let config = self.config.now();
        // The server has no sign-in. In the service nobody else reaches the container, but another machine has neighbours.
        let usual = if config.is_hosted {
            Ipv4Addr::UNSPECIFIED
        } else {
            Ipv4Addr::LOCALHOST
        };
        let address = SocketAddr::new(self.address.unwrap_or(usual.into()), config.port);
        let listener = TcpListener::bind(address).await;
        let listener = listener.map_err(|error| {
            let text = format!("The server cannot use the address {address}: {error}");
            Error::new(ErrorKind::Agent, text)
        })?;
        let stop = StopToken::new();
        let wait = tokio::spawn({
            let stop = stop.clone();
            async move {
                end_of_process().await;
                stop.stop("the process ends");
            }
        });
        tracing::info!(
            port = address.port(),
            "the server of the hosted agent starts"
        );
        let served = self.serve(listener, &stop).await;
        wait.abort();
        served
    }
}

fn readiness(is_ready: bool) -> Response {
    if is_ready {
        return json(StatusCode::OK, &json!({"status": "healthy"}));
    }
    let status = StatusCode::SERVICE_UNAVAILABLE;
    json(status, &json!({"status": "unhealthy"}))
}

/// Waits for the signal of the service, or for Ctrl+C.
async fn end_of_process() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                () = interrupt => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    interrupt.await;
}

/// What the service says about a request.
///
/// # Errors
///
/// A header of the service is there two times.
pub fn request_context(parts: &Parts) -> HostResult<RequestContext> {
    let id = parts.extensions.get::<layer::RequestId>();
    let id = id.map_or_default(|id| Arc::clone(&id.0));
    RequestContext::from_headers(&parts.headers, id)
}
