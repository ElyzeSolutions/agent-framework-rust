//! Adds the credentials and the headers of the client to each request.

use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::header::{AUTHORIZATION, HeaderName, USER_AGENT};
use http::{HeaderMap, HeaderValue};

use super::credential::{AZURE_SCOPE, Key};

const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));
const VERSION: &str = concat!("rust/", env!("CARGO_PKG_VERSION"));

/// Which header has the key.
#[derive(Debug, Clone, Copy)]
pub(super) enum Scheme {
    /// `Authorization: Bearer ...`
    Bearer,
    /// `api-key: ...`, for a key of Azure.
    ApiKey,
}

/// What the client adds to a request.
pub(super) struct Login {
    pub(super) headers: HeaderMap,
    /// `None` for a service without a key.
    pub(super) key: Option<Key>,
    pub(super) scheme: Scheme,
}

impl Login {
    fn header(&self) -> HeaderName {
        match self.scheme {
            Scheme::Bearer => AUTHORIZATION,
            Scheme::ApiKey => HeaderName::from_static("api-key"),
        }
    }

    async fn value(&self, key: &Key) -> Result<HeaderValue, TransportError> {
        let failed = |message: &str| TransportError::new(TransportErrorKind::Credential, message);
        let key = key.value(AZURE_SCOPE).await;
        let key = key.map_err(|error| failed("there is no access token").with_source(error))?;
        let text = match self.scheme {
            Scheme::Bearer => format!("Bearer {key}"),
            Scheme::ApiKey => key,
        };
        let value = HeaderValue::from_str(&text);
        let mut value =
            value.map_err(|_| failed("the key has a letter that a header cannot have"))?;
        value.set_sensitive(true);
        Ok(value)
    }
}

/// A connection with a login.
pub(super) struct Wire {
    inner: Arc<dyn Transport>,
    login: Login,
}

impl Wire {
    pub(super) fn new(inner: Arc<dyn Transport>, login: Login) -> Self {
        Self { inner, login }
    }
}

impl Transport for Wire {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let mut headers = self.login.headers.clone();
            headers.extend(std::mem::take(&mut request.headers));
            // A value of the program for this header wins.
            let name = self.login.header();
            if let Some(key) = &self.login.key
                && !headers.contains_key(&name)
            {
                headers.insert(name, self.login.value(key).await?);
            }
            request.headers = headers;
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

/// Says which framework sends the request. The variable `AGENT_FRAMEWORK_USER_AGENT_DISABLED` turns it off.
pub(super) fn add_product(headers: &mut HeaderMap, settings: &Settings) {
    let switch = settings.text("AGENT_FRAMEWORK_USER_AGENT_DISABLED");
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
