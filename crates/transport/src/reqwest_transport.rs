use std::error::Error;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use futures_core::Stream;
use futures_util::{StreamExt, stream};
use http::HeaderMap;
use http::header::AUTHORIZATION;

use tokio::time::timeout;

use crate::{
    Body, BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest,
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
        let token = Arc::clone(self);
        Box::pin(async move { Ok(token) })
    }
}

/// The longest silence when nobody chose one. A model can think for minutes before its first word.
const SILENCE: Duration = Duration::from_mins(10);
const CONNECT: Duration = Duration::from_secs(5);

/// Sends each request one time with `reqwest`. It has no retries.
pub struct HttpTransport {
    client: reqwest::Client,
    address: reqwest::Url,
    headers: HeaderMap,
    token: Option<Arc<dyn BearerToken>>,
    silence: Duration,
}

impl HttpTransport {
    /// Sends to paths below this address, for example `https://api.openai.com/v1`.
    ///
    /// # Errors
    ///
    /// The address is not a URL, or the TLS library does not start.
    pub fn new(address: &str) -> Result<Self, TransportError> {
        let failed = |message: &str, error: Box<dyn Error + Send + Sync>| {
            TransportError::new(TransportErrorKind::Other, message).with_source(error)
        };
        let folder = format!("{}/", address.trim_end_matches('/'));
        let address = reqwest::Url::parse(&folder).map_err(|error| {
            failed(
                "the address of the model service is not a URL",
                error.into(),
            )
        })?;
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT)
            .build()
            .map_err(|error| failed("the HTTP client did not start", error.into()))?;
        Ok(Self {
            client,
            address,
            headers: HeaderMap::new(),
            token: None,
            silence: SILENCE,
        })
    }

    /// Uses your own `reqwest` client, for example with a proxy or a root certificate.
    #[must_use]
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        self.client = client;
        self
    }

    /// Sends a bearer token with each request.
    #[must_use]
    pub fn with_token(mut self, token: impl BearerToken + 'static) -> Self {
        self.token = Some(Arc::new(token));
        self
    }

    /// Sends these headers with each request. A header of the client with the same name wins.
    #[must_use]
    pub fn with_headers(mut self, headers: HeaderMap) -> Self {
        self.headers = headers;
        self
    }

    /// Ends a request when the service sends nothing for this time. The default is 10 minutes. A stream can have its own limit, see
    /// [`CallInfo::idle_timeout`](crate::CallInfo::idle_timeout).
    #[must_use]
    pub fn with_silence(mut self, silence: Duration) -> Self {
        self.silence = silence;
        self
    }

    async fn once(&self, request: TransportRequest) -> Result<TransportResponse, TransportError> {
        let url = self.address.join(&request.path).map_err(|error| {
            TransportError::new(TransportErrorKind::Other, "the path is not valid")
                .with_source(error)
        })?;
        let mut headers = self.headers.clone();
        headers.extend(request.headers);
        let mut out = self
            .client
            .request(request.method, url)
            .headers(headers)
            .body(request.body);
        if let Some(token) = &self.token {
            let token = token.token().await.map_err(|error| {
                TransportError::new(TransportErrorKind::Credential, "there is no access token")
                    .with_source(error)
            })?;
            out = out.header(AUTHORIZATION, format!("Bearer {token}"));
        }
        if request
            .call
            .deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            return Err(TransportError::new(
                TransportErrorKind::TimedOut,
                "the run has no time left",
            ));
        }
        let idle = request.call.idle_timeout.filter(|_| request.call.streamed);
        let idle = idle.unwrap_or(self.silence);
        let answer = timeout(idle, out.send()).await.map_err(|_| silent(idle))?;
        let answer = answer.map_err(broken)?;
        let (status, headers) = (answer.status(), answer.headers().clone());
        let parts = answer.bytes_stream().map(|part| part.map_err(broken));
        let body = Body::stream(limited(idle, parts));
        Ok(TransportResponse::new(status, headers, body))
    }
}

impl Transport for HttpTransport {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(self.once(request))
    }

    fn server_address(&self) -> Option<&str> {
        self.address.host_str()
    }
}

/// Ends the body with an error when nothing arrives for this time.
fn limited(
    idle: Duration,
    parts: impl Stream<Item = Result<Bytes, TransportError>> + Send + 'static,
) -> impl Stream<Item = Result<Bytes, TransportError>> + Send + 'static {
    stream::unfold(Some(Box::pin(parts)), move |parts| async move {
        let mut parts = parts?;
        match timeout(idle, parts.next()).await {
            Ok(Some(Ok(part))) => Some((Ok(part), Some(parts))),
            Ok(Some(Err(error))) => Some((Err(error), None)),
            Ok(None) => None,
            Err(_) => Some((Err(silent(idle)), None)),
        }
    })
}

fn silent(idle: Duration) -> TransportError {
    let message = format!(
        "the model service sent nothing for {} seconds",
        idle.as_secs_f32()
    );
    TransportError::new(TransportErrorKind::TimedOut, message)
}

fn broken(error: reqwest::Error) -> TransportError {
    let (kind, message) = if error.is_connect() {
        (
            TransportErrorKind::Connect,
            "the model service cannot be reached",
        )
    } else if error.is_timeout() {
        (
            TransportErrorKind::TimedOut,
            "the model service did not answer in time",
        )
    } else if error.is_builder() {
        (TransportErrorKind::Other, "the request is not valid")
    } else {
        (
            TransportErrorKind::Interrupted,
            "the connection to the model service broke",
        )
    };
    TransportError::new(kind, message).with_source(error.without_url())
}
