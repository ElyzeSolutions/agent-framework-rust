//! A server that is ready to listen.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{Secret, StopToken};
use axum::Router;
use tokio::net::TcpListener;

use super::{Site, router};
use crate::listen::Place;
use crate::run::Runner;

/// A server that is ready to listen.
#[derive(Debug)]
pub struct Server {
    site: Arc<Site>,
    place: Place,
}

impl Server {
    pub(super) fn new(site: Site, place: Place) -> Self {
        Self {
            site: Arc::new(site),
            place,
        }
    }

    /// The routes, for a program with its own server. Merge them at the root, because the screen asks for `/v1/…`. They bring their
    /// own check of the address and the token, and the routes of the program stay as they are. An unknown path is answered here, so the
    /// program can have no `fallback` of its own.
    ///
    /// Give the routes the addresses of the callers with `into_make_service_with_connect_info::<SocketAddr>()`. Then a request of
    /// another computer is refused when [`DevUi::host`](super::DevUi::host) is an address of the own computer. At its end the program
    /// must call [`Self::close`].
    pub fn router(&self) -> Router {
        router::router(Arc::clone(&self.site))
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

    /// The parts that run the entities, for example to add an entity later.
    #[must_use]
    pub fn runner(&self) -> &Arc<Runner> {
        &self.site.runner
    }

    /// Listens until the token is stopped. Then it stops all runs and runs the cleanup hooks of the entities.
    ///
    /// A program without a subscriber for `tracing` gets one, so the screen can show the traces. A token that the server made itself is
    /// written to the terminal, because nobody could sign in without it. It is never in the log.
    ///
    /// # Errors
    ///
    /// The address is not free, or the connection broke.
    pub async fn serve(self, stop: StopToken) -> Result<()> {
        let listener = self.place.bind().await?;
        self.serve_on(listener, stop).await
    }

    /// The same until somebody presses `Ctrl+C`.
    ///
    /// # Errors
    ///
    /// See [`Self::serve`].
    #[cfg(feature = "cli")]
    pub async fn serve_until_ctrl_c(self) -> Result<()> {
        let stop = StopToken::new();
        let wait = stop.clone();
        let signal = tokio::spawn(async move {
            // Without the signal the server goes on, and the system can still end it.
            if tokio::signal::ctrl_c().await.is_ok() {
                wait.stop("the developer stopped the server");
            }
        });
        let done = self.serve(stop).await;
        signal.abort();
        done
    }

    /// The same as [`Self::serve`] with a listener of the program. It must listen on the address that the server was made for.
    ///
    /// # Errors
    ///
    /// The connection broke.
    pub async fn serve_on(self, listener: TcpListener, stop: StopToken) -> Result<()> {
        let ending = || self.runner().active.stop_all();
        let router = self.router();
        let served = self.place.serve(listener, router, stop, ending).await;
        self.close().await;
        served
    }

    /// Stops all runs and runs the cleanup hooks. [`Self::serve`] does it at its end.
    pub async fn close(&self) {
        self.runner().active.stop_all();
        self.runner().registry.clean().await;
    }
}
