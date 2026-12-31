use std::error::Error;
use std::sync::Arc;

use http::header::{AUTHORIZATION, HeaderName};
use http::{HeaderMap, HeaderValue};

use crate::{
    BoxFuture, SocketAnswer, Transport, TransportError, TransportErrorKind, TransportRequest,
    TransportResponse,
};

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

/// A key that never changes.
#[must_use]
pub fn fixed_token(key: &str) -> Arc<dyn BearerToken> {
    Arc::new(Arc::<str>::from(key))
}

/// Where the key of a client goes.
enum Place {
    /// `Authorization: Bearer ...`
    Bearer,
    /// Into each of these headers, as it is.
    Headers(Vec<HeaderName>),
}

impl Place {
    fn names(&self) -> &[HeaderName] {
        match self {
            Self::Bearer => &[AUTHORIZATION],
            Self::Headers(names) => names,
        }
    }
}

/// Adds the headers and the credentials of a client to each request.
///
/// A header of the request wins over the one with the same name here. So a program can send another key with one call.
pub struct Login {
    inner: Arc<dyn Transport>,
    headers: HeaderMap,
    key: Option<(Place, Arc<dyn BearerToken>)>,
}

impl Login {
    /// Sends through this transport and adds these headers. Mark a value with a key as sensitive.
    #[must_use]
    pub fn new(inner: Arc<dyn Transport>, headers: HeaderMap) -> Self {
        Self {
            inner,
            headers,
            key: None,
        }
    }

    /// Sends a bearer token with each request.
    #[must_use]
    pub fn with_token(mut self, token: Arc<dyn BearerToken>) -> Self {
        self.key = Some((Place::Bearer, token));
        self
    }

    /// Sends a key with each request, in these headers and without the word `Bearer`. A request that has one of them gets none.
    #[must_use]
    pub fn with_key(
        mut self,
        names: impl IntoIterator<Item = HeaderName>,
        key: Arc<dyn BearerToken>,
    ) -> Self {
        self.key = Some((Place::Headers(names.into_iter().collect()), key));
        self
    }
}

impl Login {
    async fn sign(
        &self,
        mut request: TransportRequest,
    ) -> Result<TransportRequest, TransportError> {
        let mut headers = self.headers.clone();
        headers.extend(std::mem::take(&mut request.headers));
        if let Some((place, key)) = &self.key
            && !place.names().iter().any(|name| headers.contains_key(name))
        {
            let key = key.token().await;
            let key = key.map_err(|error| failed("there is no access token").with_source(error))?;
            let value = match place {
                Place::Bearer => secret_header(&format!("Bearer {key}"))?,
                Place::Headers(_) => secret_header(&key)?,
            };
            for name in place.names() {
                headers.insert(name, value.clone());
            }
        }
        request.headers = headers;
        Ok(request)
    }
}

impl Transport for Login {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(async move { self.inner.send(self.sign(request).await?).await })
    }

    fn connect(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        Box::pin(async move { self.inner.connect(self.sign(request).await?).await })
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

fn failed(message: &str) -> TransportError {
    TransportError::new(TransportErrorKind::Credential, message)
}
