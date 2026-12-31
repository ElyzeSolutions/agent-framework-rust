//! Opens connections. A project has one, and its embedding models have another one with the same login.

use std::net::IpAddr;
use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::telemetry::UserAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{Login, ScopedToken, TokenCredential, Transport, TransportError};
use http::{HeaderMap, Uri};

use super::wire::Stamped;
use super::wrong;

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
    /// An address on this machine can use `http`.
    pub(super) allows_http_here: bool,
    /// What the requests say about the framework.
    pub(crate) agent: UserAgent,
}

impl Connector {
    pub(super) fn new(
        settings: &Settings,
        open: Open,
        headers: HeaderMap,
        (credential, scope): (Arc<dyn TokenCredential>, &'static str),
        allows_http_here: bool,
    ) -> Self {
        Self {
            open,
            headers,
            credential,
            scope,
            allows_http_here,
            agent: UserAgent::new(settings),
        }
    }

    /// Opens the connection. No request is sent.
    pub(crate) fn connect(&self, address: &str) -> Result<Arc<dyn Transport>> {
        self.check(address)?;
        let inner = (self.open)(address).map_err(|error| {
            let text = format!("The client cannot connect: {error}");
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        let agent = self.agent.clone().for_service(address, &HOSTS);
        let token = ScopedToken::new(Arc::clone(&self.credential), self.scope);
        let login = Login::new(Arc::new(Stamped { inner, agent }), self.headers.clone());
        Ok(Arc::new(login.with_token(Arc::new(token))))
    }

    /// Refuses an address where others could read the token on the way. The error does not repeat the address.
    fn check(&self, address: &str) -> Result<()> {
        let is_safe = address.parse::<Uri>().is_ok_and(|address| {
            let is_here = || address.host().is_some_and(is_this_machine);
            match address.scheme_str() {
                Some("https") => true,
                Some("http") => self.allows_http_here && is_here(),
                _ => false,
            }
        });
        if is_safe {
            return Ok(());
        }
        Err(wrong(
            "The endpoint must be an HTTPS URL, because it receives a token or a key. For a test on this machine, use \
             allow_http_on_this_machine.",
        ))
    }
}

/// Only names and addresses that never leave the machine.
fn is_this_machine(host: &str) -> bool {
    let address = host.trim_start_matches('[').trim_end_matches(']');
    host.eq_ignore_ascii_case("localhost")
        || address
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}
