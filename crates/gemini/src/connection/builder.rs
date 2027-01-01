//! What a program can say about a connection before it exists.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::Result;
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_transport::{BearerToken, Login, Transport, TransportError};
use http::HeaderMap;

use super::settings::{self, not_open};
use super::{Connection, DEVELOPER_URL, Place, VERTEX_URL};

/// Opens the connection to an address.
pub(crate) type Connector =
    Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// The part of a builder that the chat client and the embedding client share.
#[derive(Default)]
pub(crate) struct ConnectionOptions {
    pub(crate) api_key: Option<Secret>,
    pub(crate) enterprise: Option<bool>,
    pub(crate) vertexai: Option<bool>,
    pub(crate) project: Option<String>,
    pub(crate) location: Option<String>,
    pub(crate) credentials: Option<Arc<dyn BearerToken>>,
    pub(crate) base_url: Option<String>,
    pub(crate) api_version: Option<String>,
    pub(crate) headers: HeaderMap,
    pub(crate) env_file: Option<PathBuf>,
    pub(crate) environment: Environment,
    pub(crate) timeout: Option<Duration>,
    pub(crate) connector: Option<Connector>,
    /// A transport of the program, and the service that it goes to when it is known.
    pub(crate) given: Option<(Arc<dyn Transport>, Option<bool>)>,
}

impl ConnectionOptions {
    /// The settings with the prefix `GOOGLE_`.
    pub(crate) fn settings(&self) -> Result<Settings> {
        let settings = Settings::new("GOOGLE_").with_environment(self.environment.clone());
        match &self.env_file {
            Some(path) => settings.with_env_file(path),
            None => Ok(settings),
        }
    }

    /// Reads the settings of the connection and opens it. No request is sent.
    pub(crate) fn open(mut self, settings: &Settings) -> Result<Connection> {
        if let Some((transport, is_vertex)) = self.given.take() {
            return Ok(self.around(transport, is_vertex));
        }
        let version = settings::named(settings, "genai_api_version", self.api_version.take());
        let found = settings::find(&mut self, settings)?;
        let connect = self.connector.take();
        let connect = connect.unwrap_or_else(|| Box::new(open(self.timeout)));
        let transport = connect(&found.address).map_err(not_open)?;
        let mut login = Login::new(transport, found.headers);
        if let Some(token) = found.token {
            login = login.with_token(token);
        }
        Ok(Connection {
            transport: Arc::new(login),
            version: version_of(version, &found.place),
            place: found.place,
            service_url: found.address.trim_end_matches('/').to_owned(),
            idle_timeout: self.timeout,
        })
    }

    /// A transport of the program knows its address and its credentials, so no setting of a connection is read.
    fn around(self, transport: Arc<dyn Transport>, is_vertex: Option<bool>) -> Connection {
        let is_vertex = is_vertex.or(self.enterprise).or(self.vertexai);
        let place = if is_vertex.unwrap_or_default() {
            let project = self.project.zip(self.location);
            Place::Vertex { project }
        } else {
            Place::Developer
        };
        let known = if place.is_vertex() {
            VERTEX_URL
        } else {
            DEVELOPER_URL
        };
        let url = self.base_url.as_deref().unwrap_or(known);
        Connection {
            transport,
            version: version_of(self.api_version, &place),
            service_url: url.trim_end_matches('/').to_owned(),
            place,
            idle_timeout: self.timeout,
        }
    }
}

fn version_of(named: Option<String>, place: &Place) -> String {
    let (usual, beta) = if place.is_vertex() {
        ("v1beta1", "v1beta1")
    } else {
        ("v1", "v1beta")
    };
    match named {
        None => usual.to_owned(),
        Some(name) if name == "beta" => beta.to_owned(),
        Some(name) => name,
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

/// The methods of a builder that has a field `connection`.
macro_rules! connection_methods {
    () => {
        /// The key of the Gemini Developer API, or a key of Vertex AI. Without it `GOOGLE_API_KEY` counts.
        #[must_use]
        pub fn api_key(mut self, key: impl Into<agent_framework_core::Secret>) -> Self {
            self.connection.api_key = Some(key.into()).filter(|key| !key.is_empty());
            self
        }

        /// Goes to Vertex AI (Gemini Enterprise) or not. Without it `GOOGLE_GENAI_USE_ENTERPRISE` counts.
        #[must_use]
        pub fn enterprise(mut self, enterprise: bool) -> Self {
            self.connection.enterprise = Some(enterprise);
            self
        }

        /// The older name of [`enterprise`](Self::enterprise). Without it `GOOGLE_GENAI_USE_VERTEXAI` counts.
        #[must_use]
        pub fn vertexai(mut self, vertexai: bool) -> Self {
            self.connection.vertexai = Some(vertexai);
            self
        }

        /// The project at Google Cloud. Without it `GOOGLE_CLOUD_PROJECT` counts.
        #[must_use]
        pub fn project(mut self, project: impl Into<String>) -> Self {
            self.connection.project = Some(project.into()).filter(|text| !text.is_empty());
            self
        }

        /// The region of Vertex AI, for example `europe-west6` or `global`. Without it `GOOGLE_CLOUD_LOCATION` counts.
        #[must_use]
        pub fn location(mut self, location: impl Into<String>) -> Self {
            self.connection.location = Some(location.into()).filter(|text| !text.is_empty());
            self
        }

        /// Signs in at Vertex AI with these credentials. Without them the ones of this machine count.
        #[must_use]
        pub fn credentials(
            mut self,
            credentials: impl agent_framework_transport::BearerToken + 'static,
        ) -> Self {
            self.connection.credentials = Some(std::sync::Arc::new(credentials));
            self
        }

        /// Another address of the service, for example the one of a gateway. The path of a request goes after it.
        #[must_use]
        pub fn base_url(mut self, url: impl Into<String>) -> Self {
            self.connection.base_url = Some(url.into()).filter(|text| !text.is_empty());
            self
        }

        /// Another version of the API, for example `v1beta`. Without it `GOOGLE_GENAI_API_VERSION` counts.
        #[must_use]
        pub fn api_version(mut self, version: impl Into<String>) -> Self {
            self.connection.api_version = Some(version.into()).filter(|text| !text.is_empty());
            self
        }

        /// Headers for each request.
        #[must_use]
        pub fn headers(mut self, headers: http::HeaderMap) -> Self {
            self.connection.headers.extend(headers);
            self
        }

        /// A file with lines like `GOOGLE_API_KEY=...`. It wins over the environment. A program must trust
        /// this file, because it can name the address that gets the key.
        #[must_use]
        pub fn env_file(mut self, path: impl Into<std::path::PathBuf>) -> Self {
            self.connection.env_file = Some(path.into());
            self
        }

        /// Other variables than the ones of the process.
        #[must_use]
        pub fn environment(mut self, environment: agent_framework_core::Environment) -> Self {
            self.connection.environment = environment;
            self
        }

        /// The longest silence of the service before a request fails. The default is 10 minutes.
        #[must_use]
        pub fn timeout(mut self, silence: std::time::Duration) -> Self {
            self.connection.timeout = Some(silence);
            self
        }

        /// Sends each request through a transport of your program, for example with retries, limits and accounting.
        ///
        /// The transport knows the address, the credentials and its own headers. So no setting of a connection is read, and
        /// `headers` do not count. It goes to the Developer API, except when [`enterprise`](Self::enterprise) says something else.
        #[must_use]
        pub fn transport(
            mut self,
            transport: impl agent_framework_transport::Transport + 'static,
        ) -> Self {
            self.connection.given = Some((std::sync::Arc::new(transport), None));
            self
        }

        /// The same as [`transport`](Self::transport), for a transport that goes to Vertex AI. A project and a location that you
        /// give become a part of each path.
        #[must_use]
        pub fn vertex_transport(
            mut self,
            transport: impl agent_framework_transport::Transport + 'static,
        ) -> Self {
            self.connection.given = Some((std::sync::Arc::new(transport), Some(true)));
            self
        }

        /// Opens the connection to an address that the client found. The client still adds the credentials and the headers.
        #[must_use]
        pub fn connect_with<T: agent_framework_transport::Transport + 'static>(
            mut self,
            connect: impl FnOnce(&str) -> Result<T, agent_framework_transport::TransportError>
            + Send
            + 'static,
        ) -> Self {
            self.connection.connector = Some(Box::new(|address| {
                Ok(std::sync::Arc::new(connect(address)?))
            }));
            self
        }
    };
}
pub(crate) use connection_methods;
