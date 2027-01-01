//! What a program can say about a client before it exists.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::telemetry::UserAgent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{ClientInfo, Environment, Secret, Settings};
use agent_framework_transport::{TokenCredential, Transport, TransportError};
use http::HeaderMap;

use super::route::Route;
use super::wire::{Key, Login, Wire};
use super::{AnthropicClient, Inner, Service};

/// Opens the connection to an address.
type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// How often the client asks the service to go on with an answer that it paused.
const MOST_PAUSES: u32 = 10;

/// Makes an [`AnthropicClient`]. `P` is the platform: [`ClaudeApi`](super::ClaudeApi), [`Foundry`](super::Foundry),
/// [`Bedrock`](super::Bedrock) or [`Vertex`](super::Vertex).
///
/// A setting that you do not give comes from the file of [`env_file`](Self::env_file), and then from the environment.
#[derive(Default)]
pub struct AnthropicClientBuilder<P = super::ClaudeApi> {
    pub(super) common: Common,
    pub(super) platform: P,
}

/// The settings that each platform has.
#[derive(Default)]
pub(super) struct Common {
    pub(super) model: Option<String>,
    pub(super) base_url: Option<String>,
    pub(super) api_version: Option<String>,
    pub(super) key: Option<Key>,
    pub(super) credential: Option<Arc<dyn TokenCredential>>,
    pub(super) given: Option<Arc<dyn Transport>>,
    betas: Vec<String>,
    headers: HeaderMap,
    env_file: Option<PathBuf>,
    environment: Environment,
    connector: Option<Connector>,
    timeout: Option<Duration>,
    pauses: Option<u32>,
}

impl<P> AnthropicClientBuilder<P> {
    /// The model. At Microsoft Foundry it is the name of the deployment. The variable is `ANTHROPIC_CHAT_MODEL`.
    #[must_use]
    pub fn model(mut self, model: impl Into<String>) -> Self {
        self.common.model = filled(model);
        self
    }

    /// The address of the API, in place of the one that the platform has.
    #[must_use]
    pub fn base_url(mut self, address: impl Into<String>) -> Self {
        self.common.base_url = filled(address);
        self
    }

    /// The version of the API, for example `2023-06-01`.
    #[must_use]
    pub fn api_version(mut self, version: impl Into<String>) -> Self {
        self.common.api_version = filled(version);
        self
    }

    /// Names of beta features for each request. The open option `additional_beta_flags` adds more to one request.
    #[must_use]
    pub fn additional_beta_flags<N: Into<String>>(
        mut self,
        names: impl IntoIterator<Item = N>,
    ) -> Self {
        let names = names.into_iter().map(Into::into);
        self.common.betas.extend(names);
        self
    }

    /// Headers for each request. They win over the ones of the client.
    #[must_use]
    pub fn headers(mut self, headers: HeaderMap) -> Self {
        self.common.headers.extend(headers);
        self
    }

    /// A file with lines like `ANTHROPIC_API_KEY=...`. It wins over the environment. A program must trust
    /// this file, because it can name the address that gets the key.
    #[must_use]
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.common.env_file = Some(path.into());
        self
    }

    /// Other variables than the ones of the process.
    #[must_use]
    pub fn environment(mut self, environment: Environment) -> Self {
        self.common.environment = environment;
        self
    }

    /// Sends each request through a transport of your program, for example with retries, limits and accounting.
    ///
    /// The transport knows the address, the credentials and its own headers. So the client needs no key, and `headers` do not count.
    #[must_use]
    pub fn transport(mut self, transport: impl Transport + 'static) -> Self {
        self.common.given = Some(Arc::new(transport));
        self
    }

    /// Opens the connection to an address that the client found. The client still adds the credentials and the headers.
    #[must_use]
    pub fn connect_with<T: Transport + 'static>(
        mut self,
        connect: impl FnOnce(&str) -> Result<T, TransportError> + Send + 'static,
    ) -> Self {
        self.common.connector = Some(Box::new(|address| Ok(Arc::new(connect(address)?))));
        self
    }

    /// The longest silence of the service before the request fails. The default is 10 minutes.
    #[must_use]
    pub fn timeout(mut self, silence: Duration) -> Self {
        self.common.timeout = Some(silence);
        self
    }

    /// How often the client goes on when the service pauses a long answer (`pause_turn`). The default is 10. With 0 the caller gets
    /// the paused answer.
    #[must_use]
    pub fn max_continuations(mut self, count: u32) -> Self {
        self.common.pauses = Some(count);
        self
    }
}

pub(super) fn filled(text: impl Into<String>) -> Option<String> {
    Some(text.into()).filter(|text| !text.is_empty())
}

pub(super) fn filled_secret(text: impl Into<Secret>) -> Option<Secret> {
    Some(text.into()).filter(|text| !text.is_empty())
}

/// What a platform found.
pub(super) struct Found {
    pub(super) provider: &'static str,
    pub(super) address: String,
    pub(super) api_version: String,
    pub(super) route: Route,
    pub(super) login: Login,
}

impl Common {
    /// Reads the file of settings and the settings that each platform has.
    pub(super) fn open(&mut self) -> Result<Settings> {
        let environment = std::mem::take(&mut self.environment);
        let mut sources = Settings::new("").with_environment(environment);
        if let Some(file) = self.env_file.take() {
            sources = sources.with_env_file(file)?;
        }
        let model = self.model.take();
        self.model = model.or_else(|| sources.text("ANTHROPIC_CHAT_MODEL"));
        Ok(sources)
    }

    /// Makes the client. No request is sent.
    pub(super) fn connect(mut self, found: Found, sources: &Settings) -> Result<AnthropicClient> {
        let names = self
            .headers
            .keys()
            .filter(|name| name.as_str() != "user-agent");
        let mut names: Vec<_> = names.map(|name| name.as_str().to_owned()).collect();
        names.sort_unstable();
        let (transport, url) = if let Some(transport) = self.given.take() {
            (transport, None)
        } else {
            UserAgent::new(sources).name_client(&mut self.headers);
            let connect = self.connector.take();
            let connect = connect.unwrap_or_else(|| Box::new(open(self.timeout)));
            let inner = connect(&found.address).map_err(not_open)?;
            let wire = Wire::new(inner, self.headers, found.login, &found.address)?;
            (Arc::new(wire) as Arc<dyn Transport>, Some(found.address))
        };
        let info = ClientInfo {
            provider: found.provider.into(),
            model: self.model.clone(),
            server_address: transport.server_address().map(str::to_owned),
            ..ClientInfo::default()
        };
        let service = Service {
            provider: found.provider,
            model: self.model,
            url,
            api_version: found.api_version,
            header_names: names,
        };
        let mut betas = found.route.default_betas();
        betas.append(&mut self.betas);
        Ok(AnthropicClient(Arc::new(Inner {
            service,
            info,
            transport,
            route: found.route,
            betas,
            idle_timeout: self.timeout,
            most_pauses: self.pauses.unwrap_or(MOST_PAUSES),
        })))
    }
}

#[cfg(feature = "reqwest")]
fn open(
    timeout: Option<Duration>,
) -> impl FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> {
    move |address| {
        let mut transport = agent_framework_transport::HttpTransport::new(address)?;
        if let Some(silence) = timeout {
            transport = transport.with_silence(silence);
        }
        Ok(Arc::new(transport))
    }
}

#[cfg(not(feature = "reqwest"))]
fn open(_: Option<Duration>) -> impl FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> {
    |_| {
        let kind = agent_framework_transport::TransportErrorKind::Other;
        let text = "the feature `reqwest` is off, so the client needs a transport";
        Err(TransportError::new(kind, text))
    }
}

fn not_open(error: TransportError) -> Error {
    let text = format!("The client cannot connect: {error}");
    Error::new(ErrorKind::InvalidValue, text).with_source(error)
}

pub(super) fn with_slash(address: &str) -> String {
    format!("{}/", address.trim_end_matches('/'))
}

pub(super) fn missing(text: &str) -> Error {
    Error::new(ErrorKind::SettingNotFound, text)
}

pub(super) fn excluded(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
