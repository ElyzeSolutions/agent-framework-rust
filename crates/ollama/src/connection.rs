//! The way to a server of Ollama.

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

pub(crate) const PROVIDER: &str = "ollama";

/// The port of a server when the address names no port and no scheme.
const USUAL_PORT: u16 = 11434;

/// The number of this client in the mask of used features. Python has the same.
const FEATURE: u8 = 61;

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
    pub(crate) host: Option<String>,
    pub(crate) api_key: Option<Secret>,
    pub(crate) headers: HeaderMap,
    pub(crate) env_file: Option<PathBuf>,
    pub(crate) environment: Environment,
    pub(crate) timeout: Option<Duration>,
    pub(crate) connector: Option<Connector>,
    pub(crate) given: Option<Arc<dyn Transport>>,
}

impl ConnectionOptions {
    /// The settings with the prefix `OLLAMA_`.
    pub(crate) fn settings(&self) -> Result<Settings> {
        let settings = Settings::new("OLLAMA_").with_environment(self.environment.clone());
        match &self.env_file {
            Some(path) => settings.with_env_file(path),
            None => Ok(settings),
        }
    }

    /// Reads the settings of the connection and opens it. No request is sent.
    pub(crate) fn open(self, settings: &Settings) -> Result<Connection> {
        let host = self.host.or_else(|| settings.text("host"));
        let service_url = address(host.as_deref().unwrap_or_default());
        let idle_timeout = self.timeout;
        if let Some(transport) = self.given {
            // The transport knows its address. This one is only for people.
            let service_url = service_url.or_else(|_| address(""))?;
            return Ok(Connection {
                transport,
                service_url,
                idle_timeout,
            });
        }
        let service_url = service_url?;
        let mut headers = self.headers;
        let key = settings.get::<Secret>("api_key", self.api_key)?;
        if let Some(key) = key.filter(|key| !key.is_empty())
            && !headers.contains_key(AUTHORIZATION)
        {
            let value = secret_header(&format!("Bearer {}", key.expose())).map_err(not_open)?;
            headers.insert(AUTHORIZATION, value);
        }
        let switch = settings.with_prefix("").text(PRODUCT_SWITCH);
        name_product(&mut headers, switch.as_deref());
        let connect = self.connector.unwrap_or_else(|| Box::new(connect));
        let transport = connect(&service_url).map_err(not_open)?;
        Ok(Connection {
            transport: Arc::new(Login::new(transport, headers)),
            service_url,
            idle_timeout,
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

/// The complete address for a host as the tools of Ollama take it: `example.com`, `:8080`, `https://example.com/ollama`.
fn address(host: &str) -> Result<String> {
    let wrong = |what: &str| {
        // The host can hold a password, so the error does not repeat it.
        Error::new(
            ErrorKind::InvalidValue,
            format!("The host of Ollama {what}."),
        )
    };
    let host = host.trim();
    let (scheme, rest, port) = match host.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => ("https", rest, 443),
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("http") => ("http", rest, 80),
        Some(_) => return Err(wrong("must begin with http:// or https://")),
        None => ("http", host, USUAL_PORT),
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (place, path) = rest.split_at(end);
    if place.contains('@') {
        return Err(wrong(
            "cannot have a name and a password. Give them as a header",
        ));
    }
    // The colons of an IPv6 address are inside of brackets.
    let after = place.rfind(']').map_or(0, |end| end + 1);
    let colon = place.get(after..).and_then(|rest| rest.find(':'));
    let (name, own_port) = place.split_at(colon.map_or(place.len(), |at| after + at));
    let port = match own_port.trim_start_matches(':') {
        "" => port,
        text => text.parse().map_err(|_| wrong("has a wrong port"))?,
    };
    let name = if name.is_empty() { "127.0.0.1" } else { name };
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let path = path.trim_matches('/');
    let slash = if path.is_empty() { "" } else { "/" };
    let name = name.to_ascii_lowercase();
    Ok(format!("{scheme}://{name}:{port}{slash}{path}"))
}

/// The methods of a builder that has a field `connection`.
macro_rules! connection_methods {
    () => {
        /// The server, for example `gpu.example.com:8080` or `https://ollama.com`. Without it `OLLAMA_HOST` counts, and then this
        /// machine with the port 11434.
        #[must_use]
        pub fn host(mut self, host: impl Into<String>) -> Self {
            self.connection.host = Some(host.into()).filter(|host| !host.is_empty());
            self
        }

        /// A key for the cloud of Ollama. Without it `OLLAMA_API_KEY` counts. A server of your own needs none.
        #[must_use]
        pub fn api_key(mut self, key: impl Into<agent_framework_core::Secret>) -> Self {
            self.connection.api_key = Some(key.into()).filter(|key| !key.is_empty());
            self
        }

        /// Headers for each request.
        #[must_use]
        pub fn headers(mut self, headers: http::HeaderMap) -> Self {
            self.connection.headers.extend(headers);
            self
        }

        /// A file with lines like `OLLAMA_HOST=...`. It wins over the environment.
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

        /// The longest silence of the server before a request fails. The default is 10 minutes. A large model on a slow machine can
        /// need more before its first word.
        #[must_use]
        pub fn timeout(mut self, silence: std::time::Duration) -> Self {
            self.connection.timeout = Some(silence);
            self
        }

        /// Sends each request through a transport of your program, for example with retries, limits and accounting.
        ///
        /// The transport knows the address, the credentials and its own headers. So `api_key` and `headers` do not count.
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
