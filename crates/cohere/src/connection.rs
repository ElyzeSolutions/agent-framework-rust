//! Finds the address and the login.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind, Result, ShownUri};
use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{
    BearerToken, Login, PRODUCT_SWITCH, ScopedToken, TokenCredential, Transport, TransportError,
    fixed_token, name_product,
};
use http::{HeaderMap, HeaderValue};

use crate::COHERE_URL;

/// The scope of a token for a model in Foundry.
pub const FOUNDRY_SCOPE: &str = "https://cognitiveservices.azure.com/.default";

/// Opens the connection to an address.
pub(crate) type Connector =
    Box<dyn FnOnce(&str) -> Result<Arc<dyn Transport>, TransportError> + Send>;

/// What a program said about the way to the service.
#[derive(Default)]
pub struct Wishes {
    pub(crate) base_url: Option<String>,
    pub(crate) api_key: Option<Secret>,
    pub(crate) resource: Option<String>,
    pub(crate) credential: Option<Arc<dyn TokenCredential>>,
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

/// The way to Cohere. `settings` has the prefix `COHERE_`.
pub(crate) fn cohere(mut wishes: Wishes, settings: &Settings) -> Result<Connection> {
    let base_url = wishes.base_url.take();
    let url = base_url.or_else(|| settings.text("base_url"));
    let url = url.unwrap_or_else(|| COHERE_URL.to_owned());
    if let Some(transport) = wishes.transport.take() {
        return Ok(given(transport, url));
    }
    let key = wishes.api_key.take();
    let key = key.or_else(|| settings.text("api_key").map(Secret::from));
    let key: Secret = settings.required("api_key", key)?;
    open(wishes, settings, url, fixed_token(key.expose()))
}

/// The way to a model in Foundry.
pub(crate) fn foundry(mut wishes: Wishes, settings: &Settings) -> Result<Connection> {
    let base_url = wishes.base_url.take();
    let url = base_url.or_else(|| settings.text("foundry_base_url"));
    let resource = wishes.resource.take();
    let resource = resource.or_else(|| settings.text("foundry_resource"));
    let url = match (url, resource) {
        (Some(url), _) => Some(url),
        (None, Some(resource)) => Some(address_of(&resource)?),
        (None, None) => None,
    };
    if let Some(transport) = wishes.transport.take() {
        return Ok(given(transport, url.unwrap_or_default()));
    }
    let url = url.ok_or_else(|| {
        missing(
            "Cohere Foundry requires either `resource`/`COHERE_FOUNDRY_RESOURCE` or `base_url`/`COHERE_FOUNDRY_BASE_URL`.",
        )
    })?;
    if let Some(credential) = wishes.credential.take() {
        let is_safe = (url.get(..8)).is_some_and(|start| start.eq_ignore_ascii_case("https://"));
        if !is_safe {
            let text = "Microsoft Entra ID authentication requires an HTTPS endpoint.";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        return open(
            wishes,
            settings,
            url,
            Arc::new(ScopedToken::new(credential, FOUNDRY_SCOPE)),
        );
    }
    let key = wishes.api_key.take();
    let key = key.or_else(|| settings.text("foundry_api_key").map(Secret::from));
    let key = key.ok_or_else(|| {
        missing("Cohere Foundry requires `api_key`/`COHERE_FOUNDRY_API_KEY` or `credential`.")
    })?;
    open(wishes, settings, url, fixed_token(key.expose()))
}

fn missing(text: &str) -> Error {
    Error::new(ErrorKind::SettingNotFound, text)
}

/// The name becomes a part of the name of a host, and the key would go there.
fn address_of(resource: &str) -> Result<String> {
    let is_good = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    if !resource.bytes().all(is_good) {
        let text = "The name of a Foundry resource must have only letters, digits and hyphens.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(format!(
        "https://{resource}.services.ai.azure.com/providers/cohere"
    ))
}

/// A transport of the program knows where it goes.
fn given(transport: Arc<dyn Transport>, url: String) -> Connection {
    let host = transport.server_address();
    let url = host.map_or(url, |host| format!("https://{host}"));
    Connection { url, transport }
}

fn open(
    mut wishes: Wishes,
    settings: &Settings,
    url: String,
    token: Arc<dyn BearerToken>,
) -> Result<Connection> {
    let inner = match wishes.connector.take() {
        Some(connect) => connect(&url),
        None => connect(&url, wishes.timeout),
    };
    let inner = inner.map_err(|error| {
        let text = format!("The client cannot connect: {error}");
        Error::new(ErrorKind::InvalidValue, text).with_source(error)
    })?;
    let mut headers = HeaderMap::new();
    headers.insert("x-client-name", HeaderValue::from_static("agent-framework"));
    headers.extend(wishes.headers);
    let switch = settings.with_prefix("").text(PRODUCT_SWITCH);
    name_product(&mut headers, switch.as_deref());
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
