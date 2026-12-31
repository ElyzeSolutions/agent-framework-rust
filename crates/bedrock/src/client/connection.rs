//! Finds the region, the address and the login.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_aws::{
    CredentialSource, Credentials, EnvironmentCredentials, Login, SigningTransport,
};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{Secret, Settings};
use agent_framework_transport::{
    BoxFuture, PRODUCT_SWITCH, Transport, TransportError, TransportRequest, TransportResponse,
    name_product,
};
use http::HeaderMap;

use super::builder::Builder;

const DEFAULT_REGION: &str = "us-east-1";

/// An identity and a region that several clients share. Each part can be missing.
#[derive(Debug, Clone, Default)]
pub struct Session {
    region: Option<String>,
    login: Option<Login>,
}

impl Session {
    /// A session without a region and without an identity.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The region. It wins over the environment, and the region of a client wins over it.
    #[must_use]
    pub fn region(mut self, region: impl Into<String>) -> Self {
        self.region = Some(region.into()).filter(|region| !region.is_empty());
        self
    }

    /// Where the keys come from.
    #[must_use]
    pub fn credentials(mut self, source: impl CredentialSource + 'static) -> Self {
        self.login = Some(Login::Keys(Arc::new(source)));
        self
    }
}

/// How requests leave a client.
#[derive(Clone)]
pub struct Connection {
    pub(crate) region: String,
    pub(crate) url: String,
    pub(crate) transport: Arc<dyn Transport>,
    pub(crate) idle_timeout: Option<Duration>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("region", &self.region)
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

pub(super) fn open<C>(mut builder: Builder<C>, settings: &Settings) -> Result<Connection> {
    let plain = settings.with_prefix("");
    let of_settings = || {
        let own = settings.text("region");
        own.or_else(|| plain.first(&["AWS_REGION", "AWS_DEFAULT_REGION"]))
    };
    let given = builder.region.take();
    if let Some(transport) = builder.transport.take() {
        // The transport knows where it goes. A region of the client would only be a second opinion.
        let host = transport.server_address().map(str::to_owned);
        let region = host.as_deref().and_then(region_of).map(str::to_owned);
        let region = region.or(given).or_else(of_settings);
        let region = region.unwrap_or_else(|| DEFAULT_REGION.to_owned());
        return Ok(Connection {
            url: host.map_or_else(|| address_of(&region), |host| format!("https://{host}")),
            region,
            transport,
            idle_timeout: builder.timeout,
        });
    }
    let region = given.or(builder.session.region.take());
    let region = region.or_else(of_settings);
    let region = region.unwrap_or_else(|| DEFAULT_REGION.to_owned());
    if !region
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        // It becomes a part of the name of a host, and the signed requests would go there.
        let text = "The region must have only letters, digits and hyphens.";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    let url = builder.base_url.take();
    let url =
        url.or_else(|| plain.first(&["AWS_ENDPOINT_URL_BEDROCK_RUNTIME", "AWS_ENDPOINT_URL"]));
    let url = url.unwrap_or_else(|| address_of(&region));
    let url = url.trim_end_matches('/').to_owned();
    let login = login(&mut builder, settings);
    let timeout = builder.timeout;
    let inner = match builder.connector.take() {
        Some(connect) => connect(&url),
        None => connect(&url, timeout),
    };
    let signed = inner.and_then(|inner| SigningTransport::new(inner, &url, &region, login));
    let mut headers = HeaderMap::new();
    headers.extend(builder.headers);
    name_product(&mut headers, plain.text(PRODUCT_SWITCH).as_deref());
    Ok(Connection {
        region,
        url,
        transport: Arc::new(WithHeaders {
            inner: signed.map_err(not_open)?,
            headers,
        }),
        idle_timeout: timeout,
    })
}

/// A half key counts as none, as in Python.
fn login<C>(builder: &mut Builder<C>, settings: &Settings) -> Login {
    if let Some(login) = builder.login.take() {
        return login;
    }
    let keys = |id: Option<Secret>, secret: Option<Secret>, token: Option<Secret>| {
        let keys = Credentials::new(id?.expose(), secret?);
        let keys = match token {
            Some(token) => keys.with_session_token(token),
            None => keys,
        };
        Some(Login::Keys(Arc::new(keys)))
    };
    let token = builder.session_token.take();
    let given = keys(builder.access_key.take(), builder.secret_key.take(), token);
    let setting = |name: &str| settings.text(name).map(Secret::from);
    given
        .or_else(|| builder.session.login.take())
        .or_else(|| {
            let (id, secret) = (setting("access_key"), setting("secret_key"));
            keys(id, secret, setting("session_token"))
        })
        .or_else(|| {
            let key = settings.with_prefix("").text("AWS_BEARER_TOKEN_BEDROCK");
            key.map(|key| Login::Bearer(key.into()))
        })
        .unwrap_or_else(|| Login::Keys(Arc::new(EnvironmentCredentials::new(settings))))
}

fn address_of(region: &str) -> String {
    let end = if region.starts_with("cn-") { ".cn" } else { "" };
    format!("https://bedrock-runtime.{region}.amazonaws.com{end}")
}

/// The region in the name of a host of the service.
fn region_of(host: &str) -> Option<&str> {
    let (service, rest) = host.split_once('.')?;
    let (region, _) = rest.split_once(".amazonaws.com")?;
    matches!(service, "bedrock-runtime" | "bedrock-runtime-fips").then_some(region)
}

/// Adds the headers of the client. The ones of a request win.
struct WithHeaders {
    inner: SigningTransport,
    headers: HeaderMap,
}

impl Transport for WithHeaders {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let mut headers = self.headers.clone();
        headers.extend(std::mem::take(&mut request.headers));
        request.headers = headers;
        self.inner.send(request)
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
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

fn not_open(error: TransportError) -> Error {
    let text = format!("The client cannot connect: {error}");
    Error::new(ErrorKind::InvalidValue, text).with_source(error)
}
