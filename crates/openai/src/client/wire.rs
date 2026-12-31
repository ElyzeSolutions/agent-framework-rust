//! Adds the credentials and the headers of the client to each request.

use std::fmt::Write as _;
use std::sync::Arc;

use agent_framework_core::Settings;
use agent_framework_core::telemetry::UserAgent;
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::header::{AUTHORIZATION, HeaderName};
use http::{HeaderMap, HeaderValue};

use super::credential::{AZURE_SCOPE, Key};

/// Only these hosts, and the hosts below them, see which features a process used.
const HOSTS: [&str; 3] = [
    "cognitiveservices.azure.com",
    "openai.azure.com",
    "services.ai.azure.com",
];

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
    headers: HeaderMap,
    /// `None` for a service without a key.
    key: Option<Key>,
    scheme: Scheme,
    agent: UserAgent,
}

impl Login {
    /// `address` is the place that the requests go to.
    pub(super) fn new(
        mut headers: HeaderMap,
        key: Option<Key>,
        scheme: Scheme,
        address: &str,
        settings: &Settings,
    ) -> Self {
        let agent = UserAgent::new(settings).for_service(address, &HOSTS);
        agent.add_to(&mut headers);
        if let Some((name, value)) = agent.version_header() {
            headers.insert(name, HeaderValue::from_static(value));
        }
        Self {
            headers,
            key,
            scheme,
            agent,
        }
    }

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
            self.login.agent.stamp(&mut headers);
            request.headers = headers;
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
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
