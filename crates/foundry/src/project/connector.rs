//! Opens connections. A project has one, and its embedding models have another one with the same login.

use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_openai::client::TokenCredential;
use agent_framework_transport::usage::{self, FeatureMask};
use agent_framework_transport::{PRODUCT_SWITCH, Transport, TransportError};
use http::{HeaderMap, HeaderValue};

use super::wire::{Wire, product};
use crate::features;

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
    /// The `User-Agent` of the framework.
    pub(crate) product: Option<HeaderValue>,
    /// The environment allows the usage token.
    pub(super) sends_usage: bool,
    pub(crate) usage: &'static FeatureMask,
}

impl Connector {
    pub(super) fn new(
        settings: &Settings,
        open: Open,
        headers: HeaderMap,
        (credential, scope): (Arc<dyn TokenCredential>, &'static str),
        usage: &'static FeatureMask,
    ) -> Self {
        let is_on = |name| {
            let value = settings.text(name).unwrap_or_default();
            value.eq_ignore_ascii_case("true") || value == "1"
        };
        let is_named = !is_on(PRODUCT_SWITCH);
        Self {
            open,
            headers,
            credential,
            scope,
            product: is_named.then(|| product(settings)),
            sends_usage: is_named && !is_on(usage::DISABLED),
            usage,
        }
    }

    /// Opens the connection. No request is sent.
    pub(crate) fn connect(&self, address: &str) -> Result<Arc<dyn Transport>> {
        let inner = (self.open)(address).map_err(|error| {
            let text = format!("The client cannot connect: {error}");
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        let gets_token = self.sends_usage && usage::is_approved(address, &features::HOSTS);
        Ok(Arc::new(Wire {
            inner,
            headers: self.headers.clone(),
            credential: Arc::clone(&self.credential),
            scope: self.scope,
            product: self.product.clone(),
            usage: gets_token.then_some(self.usage),
        }))
    }
}
