//! Adds the credentials and the headers of the client to each request.

use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::header::{AUTHORIZATION, USER_AGENT};
use http::{HeaderMap, HeaderValue, Uri};

use super::aws::Signer;
use super::credential::Key;

const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
const VERSION: &str = concat!("rust/", env!("CARGO_PKG_VERSION"));

/// How the client shows the service who it is.
pub(super) enum Login {
    /// A key, in each of these headers.
    Key(Key, &'static [&'static str]),
    /// `Authorization: Bearer ...`, with a token for this scope.
    Bearer(Key, &'static str),
    Aws(Signer),
    /// There are no credentials, and this is why.
    Missing(&'static str),
}

/// A connection with a login.
pub(super) struct Wire {
    inner: Arc<dyn Transport>,
    headers: HeaderMap,
    login: Login,
    address: Uri,
}

impl Wire {
    pub(super) fn new(
        inner: Arc<dyn Transport>,
        headers: HeaderMap,
        login: Login,
        address: &str,
    ) -> Result<Self, Error> {
        let address = address.parse().map_err(|error| {
            let text = "The address of the service is not a URL.";
            Error::new(ErrorKind::InvalidValue, text).with_source(error)
        });
        Ok(Self {
            inner,
            headers,
            login,
            address: address?,
        })
    }

    async fn sign_in(&self, request: &mut TransportRequest) -> Result<(), TransportError> {
        let has = |name: &str| request.headers.contains_key(name);
        // Credentials of the program for this service win.
        if has(AUTHORIZATION.as_str()) || has("x-api-key") || has("api-key") {
            return Ok(());
        }
        match &self.login {
            Login::Key(key, names) => {
                let key = secret(key, "", "").await?;
                for name in *names {
                    request.headers.insert(*name, key.clone());
                }
            }
            Login::Bearer(key, scope) => {
                let token = secret(key, scope, "Bearer ").await?;
                request.headers.insert(AUTHORIZATION, token);
            }
            Login::Aws(signer) => signer.sign(request, &self.address).await?,
            Login::Missing(why) => return Err(failed(why)),
        }
        Ok(())
    }
}

async fn secret(key: &Key, scope: &str, before: &str) -> Result<HeaderValue, TransportError> {
    let key = key.value(scope).await;
    let key = key.map_err(|error| failed("there is no access token").with_source(error))?;
    let value = HeaderValue::from_str(&format!("{before}{key}"));
    let mut value = value.map_err(|_| failed("the key has a letter that a header cannot have"))?;
    value.set_sensitive(true);
    Ok(value)
}

fn failed(message: &str) -> TransportError {
    TransportError::new(TransportErrorKind::Credential, message)
}

impl Transport for Wire {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let mut headers = self.headers.clone();
            headers.extend(std::mem::take(&mut request.headers));
            request.headers = headers;
            self.sign_in(&mut request).await?;
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

/// Says which framework sends the request. The variable `AGENT_FRAMEWORK_USER_AGENT_DISABLED` turns it off.
pub(super) fn add_product(headers: &mut HeaderMap, sources: &Settings) {
    let switch = sources.text("AGENT_FRAMEWORK_USER_AGENT_DISABLED");
    if switch.is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "true" | "1")) {
        return;
    }
    let own = headers
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok());
    let all = own.map(|own| HeaderValue::from_str(&format!("{PRODUCT} {own}")));
    let value = all.and_then(Result::ok);
    headers.insert(
        USER_AGENT,
        value.unwrap_or_else(|| HeaderValue::from_static(PRODUCT)),
    );
    headers.insert("agent-framework-version", HeaderValue::from_static(VERSION));
}

/// Writes a text so that it can be a part of a path or of a query.
pub(super) fn encoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            // Writing to a text never fails.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}
