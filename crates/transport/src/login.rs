use std::error::Error;
use std::sync::Arc;

use http::header::{AUTHORIZATION, USER_AGENT};
use http::{HeaderMap, HeaderValue};

use crate::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};

/// The name and the version of this framework, as each client says it to its service.
pub const PRODUCT: &str = concat!("agent-framework-rust/", env!("CARGO_PKG_VERSION"));

/// Gives the bearer token for each request. Keep a token until it is old, so that this is fast.
pub trait BearerToken: Send + Sync {
    /// Returns the token without the word `Bearer`.
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn Error + Send + Sync>>>;
}

/// A fixed key.
impl BearerToken for Arc<str> {
    fn token(&self) -> BoxFuture<'_, Result<Arc<str>, Box<dyn Error + Send + Sync>>> {
        let token = Self::clone(self);
        Box::pin(async move { Ok(token) })
    }
}

/// Adds the headers and the credentials of a client to each request.
///
/// A header of the request wins over the one with the same name here. So a program can send another key with one call.
pub struct Login {
    inner: Arc<dyn Transport>,
    headers: HeaderMap,
    token: Option<Arc<dyn BearerToken>>,
}

impl Login {
    /// Sends through this transport and adds these headers. Mark a value with a key as sensitive.
    #[must_use]
    pub fn new(inner: Arc<dyn Transport>, headers: HeaderMap) -> Self {
        Self {
            inner,
            headers,
            token: None,
        }
    }

    /// Sends a bearer token with each request.
    #[must_use]
    pub fn with_token(mut self, token: Arc<dyn BearerToken>) -> Self {
        self.token = Some(token);
        self
    }
}

impl Transport for Login {
    fn send(
        &self,
        mut request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move {
            let mut headers = self.headers.clone();
            headers.extend(std::mem::take(&mut request.headers));
            if let Some(token) = &self.token
                && !headers.contains_key(AUTHORIZATION)
            {
                let token = token
                    .token()
                    .await
                    .map_err(|error| failed("there is no access token").with_source(error))?;
                headers.insert(AUTHORIZATION, secret_header(&format!("Bearer {token}"))?);
            }
            request.headers = headers;
            self.inner.send(request).await
        })
    }

    fn server_address(&self) -> Option<&str> {
        self.inner.server_address()
    }
}

/// A header with a key. It is not shown in a log.
///
/// # Errors
///
/// The key has a letter that a header cannot have, for example a line break. The error does not repeat the key.
pub fn secret_header(key: &str) -> Result<HeaderValue, TransportError> {
    let value = HeaderValue::from_str(key);
    let mut value = value.map_err(|_| failed("the key has a letter that a header cannot have"))?;
    value.set_sensitive(true);
    Ok(value)
}

/// Puts [`PRODUCT`] before the name that a program gave itself in `User-Agent`.
pub fn add_product(headers: &mut HeaderMap) {
    let own = headers.get(USER_AGENT).and_then(|own| own.to_str().ok());
    let both = own.and_then(|own| HeaderValue::from_str(&format!("{PRODUCT} {own}")).ok());
    let value = both.unwrap_or_else(|| HeaderValue::from_static(PRODUCT));
    headers.insert(USER_AGENT, value);
}

fn failed(message: &str) -> TransportError {
    TransportError::new(TransportErrorKind::Credential, message)
}
