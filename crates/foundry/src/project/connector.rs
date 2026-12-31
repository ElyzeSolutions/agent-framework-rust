//! Opens connections. A project has one, and its embedding models have another one with the same login.

use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::telemetry::UserAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{Login, ScopedToken, TokenCredential, Transport, TransportError};
use http::HeaderMap;

use super::wire::Stamped;

/// Only these hosts, and the hosts below them, see which features a process used.
const HOSTS: [&str; 3] = [
    "inference.ai.azure.com",
    "openai.azure.com",
    "services.ai.azure.com",
];

/// Opens the way to one address.
pub(super) type Open =
    Arc<dyn Fn(&str) -> Result<Arc<dyn Transport>, TransportError> + Send + Sync>;

/// What all connections of one login share.
#[derive(Clone)]
pub(crate) struct Connector {
    pub(super) open: Open,
    pub(crate) headers: HeaderMap,
    pub(super) credential: Arc<dyn TokenCredential>,
    pub(super) scope: &'static str,
    /// What the requests say about the framework.
    pub(crate) agent: UserAgent,
}

impl Connector {
    pub(super) fn new(
        settings: &Settings,
        open: Open,
        headers: HeaderMap,
        (credential, scope): (Arc<dyn TokenCredential>, &'static str),
    ) -> Self {
        Self {
            open,
            headers,
            credential,
            scope,
            agent: UserAgent::new(settings),
        }
    }

    /// Opens the connection. No request is sent.
    pub(crate) fn connect(&self, address: &str) -> Result<Arc<dyn Transport>> {
        let inner = (self.open)(address).map_err(|error| {
            let text = format!("The client cannot connect: {error}");
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        let agent = self.agent.clone().for_service(address, &HOSTS);
        let token = ScopedToken::new(Arc::clone(&self.credential), self.scope);
        let login = Login::new(Arc::new(Stamped { inner, agent }), self.headers.clone());
        Ok(Arc::new(login.with_token(Arc::new(token))))
    }
}
