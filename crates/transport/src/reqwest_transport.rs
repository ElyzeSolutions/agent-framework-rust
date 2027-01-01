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
    BearerToken, Body, BoxFuture, SocketAnswer, Transport, TransportError, TransportErrorKind,
    TransportRequest, TransportResponse, secret_header,
};

/// The longest silence when nobody chose one. A model can think for minutes before its first word.
const SILENCE: Duration = Duration::from_mins(10);
const CONNECT: Duration = Duration::from_secs(5);
/// The longest wait until a web socket is open.
#[cfg(feature = "websocket")]
const HANDSHAKE: Duration = Duration::from_secs(30);

/// Sends each request one time with `reqwest`. It has no retries.
pub struct HttpTransport {
    client: reqwest::Client,
    #[cfg(feature = "websocket")]
    sockets: reqwest::Client,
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
        let builder = || {
            reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(CONNECT)
        };
        let start = |builder: reqwest::ClientBuilder| {
            let client = builder.build();
            client.map_err(|error| failed("the HTTP client did not start", error.into()))
        };
        Ok(Self {
            client: start(builder())?,
            // A web socket starts as HTTP/1.1, and a connection with HTTP/2 cannot become one.
            #[cfg(feature = "websocket")]
            sockets: start(builder().http1_only())?,
            address,
            headers: HeaderMap::new(),
            token: None,
            silence: SILENCE,
        })
    }

    /// Uses your own `reqwest` client, for example with a proxy or a root certificate.
    ///
    /// Web sockets use it too, and they need a client with `http1_only`. Give them their own one after this call when you want
    /// HTTP/2 for the rest.
    ///
    /// The type is a part of this interface: a new major version of `reqwest` comes only with a new version of this package that can
    /// break your code. Take the client from [`agent_framework_transport::reqwest`](crate::reqwest), then the versions always fit.
    #[must_use]
    pub fn with_client(mut self, client: reqwest::Client) -> Self {
        #[cfg(feature = "websocket")]
        self.sockets.clone_from(&client);
        self.client = client;
        self
    }

    /// Uses your own `reqwest` client for web sockets. It must have `http1_only`. For the version of `reqwest`, see
    /// [`with_client`](Self::with_client).
    #[cfg(feature = "websocket")]
    #[must_use]
    pub fn with_socket_client(mut self, client: reqwest::Client) -> Self {
        self.sockets = client;
        self
    }

    /// Sends a bearer token with each request. A request that has its own `Authorization` header gets none, and the same is true for
    /// [`with_headers`](Self::with_headers).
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

    /// The request with the address, the headers and the token. It is an error when the run has no time left.
    async fn prepare(
        &self,
        client: &reqwest::Client,
        request: TransportRequest,
    ) -> Result<reqwest::RequestBuilder, TransportError> {
        let url = self.address.join(&request.path).map_err(|error| {
            TransportError::new(TransportErrorKind::Other, "the path is not valid")
                .with_source(error)
        })?;
        // A path with `/` at its start or with a whole address could take the token to another place.
        let is_below =
            url.origin() == self.address.origin() && url.path().starts_with(self.address.path());
        if !is_below || has_dots(&request.path) {
            let text = "the path leaves the address of the service";
            return Err(TransportError::new(TransportErrorKind::Other, text));
        }
        let mut headers = self.headers.clone();
        headers.extend(request.headers);
        // A header of the program wins over the token, as in `Login` and in the Python client of OpenAI. Two of them would be unclear.
        if let Some(token) = &self.token
            && !headers.contains_key(AUTHORIZATION)
        {
            let token = token.token().await.map_err(|error| {
                TransportError::new(TransportErrorKind::Credential, "there is no access token")
                    .with_source(error)
            })?;
            headers.insert(AUTHORIZATION, secret_header(&format!("Bearer {token}"))?);
        }
        let out = client
            .request(request.method, url)
            .headers(headers)
            .body(request.body);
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
        Ok(out)
    }

    async fn once(&self, request: TransportRequest) -> Result<TransportResponse, TransportError> {
        let idle = request.call.idle_timeout.filter(|_| request.call.streamed);
        let idle = idle.unwrap_or(self.silence);
        let out = self.prepare(&self.client, request).await?;
        let answer = timeout(idle, out.send()).await.map_err(|_| silent(idle))?;
        let answer = answer.map_err(broken)?;
        Ok(response(answer, idle))
    }

    #[cfg(feature = "websocket")]
    async fn open(&self, request: TransportRequest) -> Result<SocketAnswer, TransportError> {
        let limit = request.call.idle_timeout.unwrap_or(HANDSHAKE);
        let out = self.prepare(&self.sockets, request).await?;
        let work = crate::web_socket::open(out, limit);
        timeout(limit, work).await.map_err(|_| silent(limit))?
    }
}

/// Whether a step of the path is `.` or `..`, also in an encoded form. The id of a thing can be such a name, and the URL then loses the
/// step before it: the request would go to something else of the same service.
fn has_dots(path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or_default();
    path.split(['/', '\\']).any(|step| {
        let step = step.to_ascii_lowercase().replace("%2e", ".");
        matches!(&*step, "." | "..")
    })
}

pub(crate) fn response(answer: reqwest::Response, idle: Duration) -> TransportResponse {
    let (status, headers) = (answer.status(), answer.headers().clone());
    let parts = answer.bytes_stream().map(|part| part.map_err(broken));
    let body = Body::stream(limited(idle, parts));
    TransportResponse::new(status, headers, body)
}

impl Transport for HttpTransport {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        Box::pin(self.once(request))
    }

    #[cfg(feature = "websocket")]
    fn connect(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        Box::pin(self.open(request))
    }

    #[cfg(not(feature = "websocket"))]
    fn connect(&self, _: TransportRequest) -> BoxFuture<'_, Result<SocketAnswer, TransportError>> {
        let text = "web sockets need the feature `websocket` of this transport";
        let error = TransportError::new(TransportErrorKind::Other, text);
        Box::pin(std::future::ready(Err(error)))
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

pub(crate) fn broken(error: reqwest::Error) -> TransportError {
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
