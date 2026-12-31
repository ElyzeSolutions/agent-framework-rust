//! What a client talks to.

use std::fmt;

use agent_framework_core::types::ShownUri;

/// The service behind a client, for traces and logs.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ServiceInfo {
    /// The name of the provider, for example `openai`.
    pub provider: Option<String>,
    /// The address of the service.
    pub url: Option<String>,
    /// The model of a request that names none.
    pub default_model: Option<String>,
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for ServiceInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ServiceInfo")
            .field("provider", &self.provider)
            .field("url", &self.url.as_deref().map(ShownUri))
            .field("default_model", &self.default_model)
            .finish()
    }
}
