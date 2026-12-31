//! What the hosts for agents and for workflows share.

use std::sync::Arc;

use agent_framework_core::telemetry::Telemetry;
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::{FoundryServer, LiveConfig, OpenTurns};
use agent_framework_hosting::web::WebLimits;
use agent_framework_hosting::{Outlet, Turns};
use axum::response::Response;
use serde_json::Value;

use crate::failure::Failure;
use crate::request::{InvocationRequest, Place};
use crate::routes;

/// The settings that both hosts have.
#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) consents: ConsentOrigins,
    pub(crate) openapi: Option<Value>,
    pub(crate) limits: WebLimits,
    pub(crate) telemetry: Telemetry,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            consents: ConsentOrigins::default(),
            openapi: None,
            limits: WebLimits::default(),
            telemetry: Telemetry::process().clone(),
        }
    }
}

/// The part of a host that all its requests share.
pub(crate) struct Common {
    pub(crate) config: LiveConfig,
    pub(crate) settings: Settings,
    /// One session has one turn at a time.
    pub(crate) turns: Turns<String>,
    pub(crate) open: OpenTurns,
}

impl Common {
    pub(crate) fn new(config: LiveConfig, settings: Settings) -> Self {
        Self {
            config,
            settings,
            turns: Turns::default(),
            open: OpenTurns::default(),
        }
    }

    /// Gives something to the caller. A caller that reads slowly must not hold the end of the server, so then it gives `false`: the
    /// caller misses a part and must not learn that its answer is complete.
    pub(crate) async fn send<T>(&self, out: &Outlet<T>, item: T) -> bool {
        tokio::select! {
            biased;
            () = out.send(item) => true,
            _ = self.open.closing().stopped() => false,
        }
    }
}

/// A host that answers `POST /invocations`.
pub(crate) trait Invoke: Send + Sync + Sized + 'static {
    fn common(&self) -> &Common;

    /// Makes one turn. `place` is checked already.
    fn answer(
        self: Arc<Self>,
        request: Arc<InvocationRequest>,
        place: Place,
    ) -> impl Future<Output = Result<Response, Failure>> + Send;
}

/// Adds the routes of a host. At the end of the server its turns stop, and each one saves what it has.
pub(crate) fn install<H: Invoke>(server: FoundryServer, host: H) -> FoundryServer {
    let host = Arc::new(host);
    let open = Arc::clone(&host);
    let server = server.with_routes(routes::routes(host));
    server.on_drain(move || async move {
        open.common().open.close().await;
        Ok(())
    })
}
