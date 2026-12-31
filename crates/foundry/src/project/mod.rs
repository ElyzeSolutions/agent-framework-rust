//! The connection to a Foundry project: its address, the login, the headers, and the services that are not a model.

mod builder;
mod connector;
mod rest;
mod token;
mod wire;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_transport::Transport;
use agent_framework_transport::usage::FeatureMask;
use http::Method;
use serde_json::Value;

pub use builder::FoundryProjectBuilder;
pub(crate) use builder::{setting, settings, wrong};
pub(crate) use connector::Connector;
pub(crate) use rest::{call, encoded, exchange};
pub use token::{AccessToken, CachedCredential, TokenSource};
pub(crate) use wire::Route;

/// The scope of a token for Foundry.
pub const FOUNDRY_SCOPE: &str = "https://ai.azure.com/.default";

/// A connection to one Foundry project. A clone is the same connection.
///
/// Make one and give it to all clients, so they share the connection and the token.
#[derive(Clone)]
pub struct FoundryProject(Arc<Inner>);

struct Inner {
    endpoint: Option<String>,
    transport: Arc<dyn Transport>,
    usage: &'static FeatureMask,
    /// `None`: the transport is the one of the program.
    connector: Option<Connector>,
}

impl FoundryProject {
    /// Starts to connect to a project.
    #[must_use]
    pub fn builder() -> FoundryProjectBuilder {
        FoundryProjectBuilder::default()
    }

    /// Uses a transport of your program. It gets paths below the address of the project, for example `openai/v1/responses`.
    ///
    /// The transport knows the address, the credentials and its own headers. The framework adds nothing to a request.
    #[must_use]
    pub fn from_transport(transport: impl Transport + 'static) -> Self {
        Self(Arc::new(Inner {
            endpoint: None,
            transport: Arc::new(transport),
            usage: FeatureMask::process(),
            connector: None,
        }))
    }

    /// The address of the project without a slash at the end. A transport of your program knows it alone.
    #[must_use]
    pub fn endpoint(&self) -> Option<&str> {
        self.0.endpoint.as_deref()
    }

    /// The connection string of the Application Insights resource of the project, for an exporter of traces. It has a key in it.
    ///
    /// `None`, and a warning in the log, when the project has no such resource.
    ///
    /// # Errors
    ///
    /// The project does not answer, or it refuses the request.
    pub async fn application_insights(&self) -> Result<Option<String>> {
        let path = "connections?connectionType=AppInsights&api-version=v1";
        let found = self.call(Method::GET, path, None, &[]).await?;
        let name = found.pointer("/value/0/name").and_then(Value::as_str);
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            tracing::warn!("the project has no connection to Application Insights");
            return Ok(None);
        };
        let name = encoded(name);
        let path = format!("connections/{name}/getConnectionWithCredentials?api-version=v1");
        let found = self.call(Method::POST, &path, None, &[]).await?;
        let key = found.pointer("/credentials/key").and_then(Value::as_str);
        if key.is_none() {
            tracing::warn!("the connection to Application Insights has no key");
        }
        Ok(key.map(str::to_owned))
    }

    pub(crate) fn transport(&self) -> Arc<dyn Transport> {
        Arc::clone(&self.0.transport)
    }

    /// Opens other connections with the login of this project.
    pub(crate) fn connector(&self) -> Option<&Connector> {
        self.0.connector.as_ref()
    }

    /// Says that a feature of this crate was used.
    pub(crate) fn mark(&self, feature: u8) {
        self.0.usage.mark(feature);
    }
}

impl fmt::Debug for FoundryProject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundryProject")
            .field("endpoint", &self.0.endpoint)
            .finish_non_exhaustive()
    }
}
