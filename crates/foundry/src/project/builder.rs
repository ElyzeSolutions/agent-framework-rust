//! What a program can say about a project before the connection exists.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Environment, Settings};
use agent_framework_openai::client::TokenCredential;
use agent_framework_transport::usage::FeatureMask;
use agent_framework_transport::{Transport, TransportError};
use http::HeaderMap;

use super::wire::{Wire, product};
use super::{FoundryProject, Inner};

type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// Makes a [`FoundryProject`].
///
/// An address that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct FoundryProjectBuilder {
    pub(crate) endpoint: Option<String>,
    pub(crate) env_file: Option<PathBuf>,
    pub(crate) environment: Environment,
    pub(crate) timeout: Option<Duration>,
    credential: Option<Arc<dyn TokenCredential>>,
    headers: HeaderMap,
    connector: Option<Connector>,
    usage: Option<&'static FeatureMask>,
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
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.connector = Some(Box::new(|address| Ok(Arc::new(connect(address)?))));
        self
    }

    /// The longest silence of the service before a request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.timeout = Some(silence);
        self
    }

    /// Counts the used features in another place than the one of the process, for example in a test.
    #[must_use]
    pub fn usage(mut self, mask: &'static FeatureMask) -> Self {
        self.usage = Some(mask);
        self
    }

    /// Makes the connection. No request is sent, and no token is asked for.
    ///
    /// # Errors
    ///
    /// The address or the credential is missing.
    pub fn build(self) -> Result<FoundryProject> {
        let settings = settings(self.env_file.as_deref(), &self.environment)?;
        self.open(&settings)
    }

    pub(crate) fn open(self, settings: &Settings) -> Result<FoundryProject> {
        let endpoint = setting(self.endpoint, settings, "FOUNDRY_PROJECT_ENDPOINT");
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
        let credential = self.credential.ok_or_else(|| {
            wrong("Azure credential is required when using project_endpoint without a project_client.")
        })?;
        let timeout = self.timeout;
        let connect = self.connector;
        let connect = connect.unwrap_or_else(|| Box::new(move |address| open(address, timeout)));
        let transport = connect(&endpoint).map_err(|error| {
            let text = format!("The client cannot connect: {error}");
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        })?;
        let usage = self.usage.unwrap_or_else(FeatureMask::process);
        let (product, usage_token) = product(settings, &endpoint, usage);
        let transport = Wire {
            inner: transport,
            headers: self.headers,
            credential,
            product,
            usage: usage_token,
        };
        Ok(FoundryProject(Arc::new(Inner {
            endpoint: Some(endpoint),
            transport: Arc::new(transport),
            usage,
        })))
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
