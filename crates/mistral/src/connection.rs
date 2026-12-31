//! The way to Mistral AI.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{Environment, Secret, Settings};
use agent_framework_transport::usage::FeatureMask;
use agent_framework_transport::{
    Login, PRODUCT_SWITCH, Transport, TransportError, TransportRequest, TransportResponse,
    name_product, secret_header,
};
use http::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};
use http::{HeaderMap, Method};

use crate::errors::Failure;

pub(crate) const PROVIDER: &str = "mistralai";

const MISTRAL_URL: &str = "https://api.mistral.ai";

/// The silence that the client of Mistral for Python allows too.
const USUAL_TIMEOUT: Duration = Duration::from_secs(60);

/// The number of this client in the mask of used features. Python has the same.
const FEATURE: u8 = 60;

pub(crate) struct Connection {
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) service_url: String,
    idle_timeout: Option<Duration>,
}

impl Connection {
    /// Makes a request. A path is relative to the address of the server.
    pub(crate) fn request(&self, path: &str, body: &JsonMap) -> Result<TransportRequest> {
        let mut request = TransportRequest::new(Method::POST, path, serde_json::to_vec(body)?);
        let json = HeaderValue::from_static("application/json");
        request.headers.insert(CONTENT_TYPE, json.clone());
        request.headers.insert(ACCEPT, json);
        request.call.idle_timeout = self.idle_timeout;
        Ok(request)
    }

    /// Sends a request and waits for the head of the answer.
    pub(crate) async fn send(
        &self,
        request: TransportRequest,
        failure: Failure,
    ) -> Result<TransportResponse> {
        FeatureMask::process().mark(FEATURE);
        let answer = self.transport.send(request).await;
        let answer = answer.map_err(|error| failure.no_answer(error))?;
        if answer.status.is_success() {
            Ok(answer)
        } else {
            Err(failure.refusal(answer).await)
        }
    }
}

/// Opens the connection to an address.
type Connector = Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// The part of a builder that the chat client and the embedding client share.
#[derive(Default)]
pub(crate) struct ConnectionOptions {
    pub(crate) server_url: Option<String>,
    pub(crate) api_key: Option<Secret>,
    pub(crate) headers: HeaderMap,
    pub(crate) env_file: Option<PathBuf>,
    pub(crate) environment: Environment,
    pub(crate) timeout: Option<Duration>,
    pub(crate) connector: Option<Connector>,
    pub(crate) given: Option<Arc<dyn Transport>>,
}

impl ConnectionOptions {
    /// The settings with the prefix `MISTRAL_`.
    pub(crate) fn settings(&self) -> Result<Settings> {
        let settings = Settings::new("MISTRAL_").with_environment(self.environment.clone());
        match &self.env_file {
            Some(path) => settings.with_env_file(path),
            None => Ok(settings),
        }
    }

    /// Reads the settings of the connection and opens it. No request is sent.
    pub(crate) fn open(self, settings: &Settings) -> Result<Connection> {
        if let Some(transport) = self.given {
            // The transport knows its address and its login. This address is only for people.
            let service_url = match transport.server_address() {
                Some(host) if host.contains("://") => host.to_owned(),
                Some(host) => format!("https://{host}"),
                None => MISTRAL_URL.to_owned(),
            };
            return Ok(Connection {
                transport,
                service_url,
                idle_timeout: self.timeout,
            });
        }
        let mut headers = self.headers;
        if !headers.contains_key(AUTHORIZATION) {
            let key: Secret = settings.required("api_key", self.api_key)?;
            let value = secret_header(&format!("Bearer {}", key.expose())).map_err(not_open)?;
            headers.insert(AUTHORIZATION, value);
        }
        let switch = settings.with_prefix("").text(PRODUCT_SWITCH);
        name_product(&mut headers, switch.as_deref());
        let url = self.server_url.or_else(|| settings.text("server_url"));
        let service_url = address(url.as_deref().unwrap_or(MISTRAL_URL))?;
        let connect = self.connector.unwrap_or_else(|| Box::new(connect));
        let transport = connect(&service_url).map_err(not_open)?;
        Ok(Connection {
            transport: Arc::new(Login::new(transport, headers)),
            service_url,
            idle_timeout: Some(self.timeout.unwrap_or(USUAL_TIMEOUT)),
        })
    }
}

#[cfg(feature = "reqwest")]
fn connect(address: &str) -> Result<Arc<dyn Transport>, TransportError> {
    Ok(Arc::new(agent_framework_transport::HttpTransport::new(
        address,
    )?))
}

#[cfg(not(feature = "reqwest"))]
fn connect(_: &str) -> Result<Arc<dyn Transport>, TransportError> {
    let kind = agent_framework_transport::TransportErrorKind::Other;
    let text = "the feature `reqwest` is off, so the client needs a transport";
    Err(TransportError::new(kind, text))
}

fn not_open(error: TransportError) -> Error {
    let text = format!("The client cannot connect: {error}");
    Error::new(ErrorKind::InvalidValue, text).with_source(error)
}

/// The address of the API without a slash at the end.
fn address(url: &str) -> Result<String> {
    let wrong = |what: &str| {
        // The address can hold a password, so the error does not repeat it.
        let text = format!("The server_url of Mistral {what}.");
        Error::new(ErrorKind::InvalidValue, text)
    };
    let (_, rest) = url
        .split_once("://")
        .ok_or_else(|| wrong("must begin with https:// or http://"))?;
    let host = rest.split('/').next().unwrap_or_default();
    if host.contains('@') {
        return Err(wrong(
            "cannot have a name and a password. Give them as a header",
        ));
    }
    if rest.contains(['?', '#']) {
        return Err(wrong("cannot have a query"));
    }
    Ok(url.trim_end_matches('/').to_owned())
}

/// The methods of a builder that has a field `connection`.
macro_rules! connection_methods {
    () => {
        /// The address of the API. Without it `MISTRAL_SERVER_URL` counts, and then `https://api.mistral.ai`.
        #[must_use]
        pub fn server_url(mut self, url: impl Into<String>) -> Self {
            self.connection.server_url = Some(url.into()).filter(|url| !url.is_empty());
            self
        }

        /// The key. Without it `MISTRAL_API_KEY` counts.
        #[must_use]
        pub fn api_key(mut self, key: impl Into<agent_framework_core::Secret>) -> Self {
            self.connection.api_key = Some(key.into()).filter(|key| !key.is_empty());
            self
        }

        /// Headers for each request. With an own `Authorization` the client needs no key.
        #[must_use]
        pub fn headers(mut self, headers: http::HeaderMap) -> Self {
            self.connection.headers.extend(headers);
            self
        }

        /// A file with lines like `MISTRAL_API_KEY=...`. It wins over the environment.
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

        /// The longest silence of the service before a request fails. The default is one minute.
        #[must_use]
        pub fn timeout(mut self, silence: std::time::Duration) -> Self {
            self.connection.timeout = Some(silence);
            self
        }

        /// Sends each request through a transport of your program, for example with retries, limits and accounting.
        ///
        /// The transport knows the address, the credentials and its own headers. So `server_url`, `api_key` and `headers` do not count,
        /// and it keeps its own times too, unless you call `timeout`.
        #[must_use]
        pub fn transport(
            mut self,
            transport: impl agent_framework_transport::Transport + 'static,
        ) -> Self {
            self.connection.given = Some(std::sync::Arc::new(transport));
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
