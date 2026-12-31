//! What a program can say about a project before the connection exists.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Settings};
use agent_framework_transport::{TokenCredential, Transport, TransportError};
use http::HeaderMap;

use super::connector::{Connector, Open};
use super::{FOUNDRY_SCOPE, FoundryProject, Inner};

/// Makes a [`FoundryProject`].
///
/// An address that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct FoundryProjectBuilder {
    pub(crate) endpoint: Option<String>,
    pub(crate) env_file: Option<PathBuf>,
    pub(crate) environment: Environment,
    pub(crate) timeout: Option<Duration>,
    pub(crate) credential: Option<Arc<dyn TokenCredential>>,
    pub(crate) headers: HeaderMap,
    open: Option<Open>,
    allows_http_here: bool,
}

impl FoundryProjectBuilder {
    /// The address, for example `https://name.services.ai.azure.com/api/projects/project`. Its variable is `FOUNDRY_PROJECT_ENDPOINT`.
    #[must_use]
    pub fn endpoint(mut self, endpoint: impl Into<String>) -> Self {
        self.endpoint = Some(endpoint.into());
        self
    }

    /// Signs in with tokens for the scope [`FOUNDRY_SCOPE`](super::FOUNDRY_SCOPE). The credential is asked before each request, so give a
    /// slow one as a [`CachedCredential`](super::CachedCredential).
    #[must_use]
    pub fn credential(mut self, credential: impl TokenCredential + 'static) -> Self {
        self.credential = Some(Arc::new(credential));
        self
    }

    /// Headers for each request. A `User-Agent` takes the place of the one of the framework.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.headers.extend(headers);
        self
    }

    /// A file with lines like `FOUNDRY_PROJECT_ENDPOINT=...`. It wins over the environment.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.environment = environment;
        self
    }

    /// Opens the connection to the address that was found. The project still adds the login and the headers.
    ///
    /// An embedding client opens a second connection with it, because the embedding models of a project have another address.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl Fn(&str) -> Result<T, TransportError> + Send + Sync + 'static,
    ) -> Self {
        self.open = Some(Arc::new(move |address| Ok(Arc::new(connect(address)?))));
        self
    }

    /// Allows an address with `http` when it is on this machine, for a test with a false service. Every other address needs `https`.
    #[must_use]
    pub const fn allow_http_on_this_machine(mut self, allow: bool) -> Self {
        self.allows_http_here = allow;
        self
    }

    /// The longest silence of the service before a request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.timeout = Some(silence);
        self
    }

    /// Makes the connection. No request is sent, and no token is asked for.
    ///
    /// # Errors
    ///
    /// The address or the credential is missing, or the address has a password in it or does not use `https`.
    pub fn build(self) -> Result<FoundryProject> {
        let settings = settings(self.env_file.as_deref(), &self.environment)?;
        self.open(&settings)
    }

    pub(crate) fn open(self, settings: &Settings) -> Result<FoundryProject> {
        let endpoint = setting(self.endpoint.clone(), settings, "FOUNDRY_PROJECT_ENDPOINT");
        let endpoint = endpoint.ok_or_else(|| {
            wrong(
                "Either 'project_endpoint' or 'project_client' is required. Set project_endpoint via parameter or \
                 'FOUNDRY_PROJECT_ENDPOINT' environment variable.",
            )
        })?;
        let endpoint = endpoint.trim_end_matches('/').to_owned();
        if endpoint.is_empty() {
            return Err(wrong(
                "Azure AI project endpoint is required. Set via 'project_endpoint' parameter or 'FOUNDRY_PROJECT_ENDPOINT' \
                 environment variable.",
            ));
        }
        // They would come back in the address of each client. The login has its own place.
        let host = endpoint.split_once("://").map_or(&*endpoint, |it| it.1);
        let host = host.split(['/', '?', '#']).next().unwrap_or_default();
        if host.contains('@') {
            return Err(wrong(
                "The project endpoint must not have a user name or a password in it.",
            ));
        }
        let credential = self.credential.clone().ok_or_else(|| {
            wrong("Azure credential is required when using project_endpoint without a project_client.")
        })?;
        let connector = self.connector(settings, credential, FOUNDRY_SCOPE);
        Ok(FoundryProject(Arc::new(Inner {
            transport: connector.connect(&endpoint)?,
            endpoint: Some(endpoint),
            connector: Some(connector),
        })))
    }

    /// The way to open connections with the headers of this builder.
    pub(crate) fn connector(
        self,
        settings: &Settings,
        credential: Arc<dyn TokenCredential>,
        scope: &'static str,
    ) -> Connector {
        let timeout = self.timeout;
        let ready = || -> Open { Arc::new(move |address: &str| open(address, timeout)) };
        let open = self.open.unwrap_or_else(ready);
        let login = (credential, scope);
        Connector::new(settings, open, self.headers, login, self.allows_http_here)
    }
}

/// A value of the program, also an empty one, else the one of the file or the environment.
pub(crate) fn setting(own: Option<String>, settings: &Settings, name: &str) -> Option<String> {
    own.or_else(|| settings.text(name))
}

/// The places of the settings that a program does not give.
pub(crate) fn settings(file: Option<&Path>, environment: &Environment) -> Result<Settings> {
    let settings = Settings::new("").with_environment(environment.clone());
    match file {
        Some(file) => settings.with_env_file(file),
        None => Ok(settings),
    }
}

pub(crate) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}

#[cfg(feature = "reqwest")]
fn open(address: &str, timeout: Option<Duration>) -> Result<Arc<dyn Transport>, TransportError> {
    let mut transport = agent_framework_transport::HttpTransport::new(address)?;
    if let Some(silence) = timeout {
        transport = transport.with_silence(silence);
    }
    Ok(Arc::new(transport))
}

#[cfg(not(feature = "reqwest"))]
fn open(_: &str, _: Option<Duration>) -> Result<Arc<dyn Transport>, TransportError> {
    let kind = agent_framework_transport::TransportErrorKind::Other;
    let text = "the feature `reqwest` is off, so the project needs a transport";
    Err(TransportError::new(kind, text))
}
