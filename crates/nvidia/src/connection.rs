//! Finds the address and the login.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{
    BearerToken, Login, PRODUCT_SWITCH, Transport, TransportError, name_product,
};
use http::HeaderMap;

use crate::NVIDIA_URL;

/// Opens the connection to an address.
pub(crate) type Connector =
    Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// What a program said about the way to the service.
#[derive(Default)]
pub struct Wishes {
    pub(crate) base_url: Option<String>,
    pub(crate) api_key: Option<Secret>,
    pub(crate) headers: HeaderMap,
    pub(crate) transport: Option<Arc<dyn Transport>>,
    pub(crate) connector: Option<Connector>,
    pub(crate) timeout: Option<Duration>,
}

/// How requests leave the client.
pub struct Connection {
    pub(crate) url: String,
    pub(crate) transport: Arc<dyn Transport>,
}

/// An address can have a user or a query, and these can be a secret.
impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("url", &ShownUri(&self.url))
            .finish_non_exhaustive()
    }
}

/// `settings` has the prefix `NVIDIA_`.
pub(crate) fn open(mut wishes: Wishes, settings: &Settings) -> Result<Connection> {
    let given = wishes.base_url.take();
    if let Some(transport) = wishes.transport.take() {
        // A transport knows only its host. So the address of the program counts first.
        let host = transport.server_address();
        let url = given.or_else(|| host.map(|host| format!("https://{host}")));
        let url = url.unwrap_or_else(|| NVIDIA_URL.to_owned());
        return Ok(Connection { url, transport });
    }
    let url = given.or_else(|| settings.text("base_url"));
    let url = url.unwrap_or_else(|| NVIDIA_URL.to_owned());
    let key = wishes.api_key.take();
    let key = key.or_else(|| settings.text("api_key").map(Secret::from));
    let key = key.ok_or_else(|| {
        let text =
            "An NVIDIA API key is required. Set NVIDIA_API_KEY, or give an api_key or a transport.";
        Error::new(ErrorKind::SettingNotFound, text)
    })?;
    let inner = match wishes.connector.take() {
        Some(connect) => connect(&url),
        None => connect(&url, wishes.timeout),
    };
    let inner = inner.map_err(|error| {
        let text = format!("The client cannot connect: {error}");
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })?;
    let mut headers = wishes.headers;
    let switch = settings.with_prefix("").text(PRODUCT_SWITCH);
    name_product(&mut headers, switch.as_deref());
    let token: Arc<dyn BearerToken> = Arc::new(Arc::<str>::from(key.expose()));
    let transport = Arc::new(Login::new(inner, headers).with_token(token));
    Ok(Connection { url, transport })
}

#[cfg(feature = "reqwest")]
fn connect(address: &str, timeout: Option<Duration>) -> Result<Arc<dyn Transport>, TransportError> {
    let mut transport = agent_framework_transport::HttpTransport::new(address)?;
    if let Some(silence) = timeout {
        transport = transport.with_silence(silence);
    }
    Ok(Arc::new(transport))
}

#[cfg(not(feature = "reqwest"))]
fn connect(_: &str, _: Option<Duration>) -> Result<Arc<dyn Transport>, TransportError> {
    let kind = agent_framework_transport::TransportErrorKind::Other;
    let text = "the feature `reqwest` is off, so the client needs a transport";
    Err(TransportError::new(kind, text))
}
