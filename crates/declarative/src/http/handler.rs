//! The ready handler for the requests of a workflow.

use std::fmt;
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_transport::{TransportError, TransportErrorKind};
use bytes::Bytes;
use http::header::{ACCEPT_ENCODING, CONTENT_LENGTH, CONTENT_TYPE, HOST, TRANSFER_ENCODING};
use http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Uri};
use reqwest::Url;
use reqwest::redirect::Policy;
use tokio::sync::OnceCell;

use super::client::HttpClient;
use super::{Allowed, HttpRequestHandler, HttpRequestInfo, HttpRequestResult, address, decode};

/// The longest body of an answer when nobody chose one: 10 MiB.
const BODY: usize = 10 * 1024 * 1024;

/// The longest silence of a server without a time in the request.
const SILENCE: Duration = Duration::from_secs(5);

/// The clients of a handler that got none.
struct OwnClients {
    /// Stops after a short silence.
    quick: Arc<dyn HttpClient>,
    /// For a request with its own time.
    patient: Arc<dyn HttpClient>,
}

type Choose = dyn Fn(HttpRequestInfo) -> BoxFuture<'static, Result<Option<Arc<dyn HttpClient>>>>
    + Send
    + Sync;

/// Sends the requests of a workflow to the servers that the program allows.
///
/// Its own client keeps no cookie, follows no redirect, and waits 5 seconds for the next part of an answer when the request has no
/// time. A body can have 10 MiB,
/// also after its content encodings `gzip` and `deflate` are taken away.
///
/// ```
/// use agent_framework_declarative::{DefaultHttpRequestHandler, WorkflowFactory};
///
/// # fn main() -> agent_framework_core::types::Result<()> {
/// let http = DefaultHttpRequestHandler::to(["https://api.example.com"])?;
/// let factory = WorkflowFactory::new().http_request_handler(http);
/// # Ok(())
/// # }
/// ```
pub struct DefaultHttpRequestHandler {
    allowed: Allowed,
    client: Option<Arc<dyn HttpClient>>,
    choose: Option<Box<Choose>>,
    own: OnceCell<OwnClients>,
    limit: usize,
}

impl DefaultHttpRequestHandler {
    /// Sends only to these servers. Each one is a scheme, a host and a port when it is not the usual one, for example
    /// `https://api.example.com`.
    ///
    /// # Errors
    ///
    /// An address is no absolute HTTP or HTTPS URL, or it has more than a server in it.
    pub fn to<S: AsRef<str>>(servers: impl IntoIterator<Item = S>) -> Result<Self> {
        Ok(Self::with(Allowed::only(servers)?))
    }

    /// Sends to each server that a definition names, also in the own network of the program. Use it only when you wrote the
    /// definitions, and when no formula puts data from outside into an address.
    #[must_use]
    pub fn to_any_server() -> Self {
        Self::with(Allowed::any())
    }

    fn with(allowed: Allowed) -> Self {
        Self {
            allowed,
            client: None,
            choose: None,
            own: OnceCell::new(),
            limit: BODY,
        }
    }

    /// Sends with this client, for example a `reqwest::Client` with a proxy. Its own rules hold for cookies, redirects and times, and the time
    /// of a request can only make it shorter. When
    /// it follows a redirect, the new server is not in the check of this handler.
    #[must_use]
    pub fn client(mut self, client: impl HttpClient + 'static) -> Self {
        self.client = Some(Arc::new(client));
        self
    }

    /// Chooses a client for each request, for example by the name of the connection. The function sees the address in its normal
    /// form, with the whole query: exactly what goes out. With `None` the other client sends the request.
    #[must_use]
    pub fn choose_client<F, B>(mut self, choose: F) -> Self
    where
        F: Fn(HttpRequestInfo) -> B + Send + Sync + 'static,
        B: Future<Output = Result<Option<Arc<dyn HttpClient>>>> + Send + 'static,
    {
        self.choose = Some(Box::new(move |request| Box::pin(choose(request))));
        self
    }

    /// Sets the longest body of an answer in bytes. It holds for the bytes on the wire and after each step of decoding.
    #[must_use]
    pub fn max_response_body_bytes(mut self, bytes: NonZeroUsize) -> Self {
        self.limit = bytes.get();
        self
    }

    /// The request as the server gets it.
    fn prepare(&self, mut info: HttpRequestInfo) -> Result<(HttpRequestInfo, Url)> {
        info.method = info.method.trim().to_ascii_uppercase();
        if info.method.is_empty() {
            let text = "The method of a request must not be empty";
            return Err(Error::new(ErrorKind::InvalidValue, text));
        }
        let url = self.allowed.check(&info.url)?;
        let url = address::with_query(url, &info.query_parameters);
        info.query_parameters.clear();
        info.url = url.to_string();
        Ok((info, url))
    }

    async fn client_for(&self, info: &HttpRequestInfo) -> Result<Arc<dyn HttpClient>> {
        if let Some(choose) = &self.choose
            && let Some(client) = choose(info.clone()).await?
        {
            return Ok(client);
        }
        if let Some(client) = &self.client {
            return Ok(Arc::clone(client));
        }
        let own = self.own.get_or_try_init(|| async {
            Ok::<_, Error>(OwnClients {
                quick: own_client(Some(SILENCE))?,
                patient: own_client(None)?,
            })
        });
        let own = own.await?;
        Ok(Arc::clone(match info.timeout {
            Some(_) => &own.patient,
            None => &own.quick,
        }))
    }

    async fn exchange(&self, info: HttpRequestInfo) -> Result<HttpRequestResult> {
        let (info, url) = self.prepare(info)?;
        let request = request(&info, &url)?;
        let method = request.method().clone();
        let client = self.client_for(&info).await?;
        let answer = client.send(request).await.map_err(failed)?;
        let (head, body) = answer.into_parts();
        let steps = decode::steps(&method, head.status, &head.headers)?;
        let body = body.read(self.limit).await.map_err(failed)?;
        let body = decode::decode(body.into(), &steps, self.limit)?;
        let headers = head.headers.iter().map(|(name, value)| {
            let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
            (name.as_str().to_owned(), value)
        });
        Ok(HttpRequestResult {
            status: head.status.as_u16(),
            headers: headers.collect(),
            body: decode::text(body, &head.headers),
        })
    }
}

impl HttpRequestHandler for DefaultHttpRequestHandler {
    fn send(&self, request: HttpRequestInfo) -> BoxFuture<'_, Result<HttpRequestResult>> {
        Box::pin(async move {
            let Some(limit) = request.timeout else {
                return self.exchange(request).await;
            };
            let answer = tokio::time::timeout(limit, self.exchange(request)).await;
            answer.unwrap_or_else(|error| {
                let text = "The request had no answer in time";
                Err(Error::new(ErrorKind::TimedOut, text).with_source(error))
            })
        })
    }
}

impl fmt::Debug for DefaultHttpRequestHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DefaultHttpRequestHandler")
            .field("allowed", &self.allowed)
            .field("max_response_body_bytes", &self.limit)
            .finish_non_exhaustive()
    }
}

/// A client that keeps nothing between two requests: two workflows can share it.
fn own_client(silence: Option<Duration>) -> Result<Arc<dyn HttpClient>> {
    let encodings = HeaderValue::from_static("gzip, deflate");
    let mut client = reqwest::Client::builder()
        .redirect(Policy::none())
        .connect_timeout(SILENCE)
        .default_headers(HeaderMap::from_iter([(ACCEPT_ENCODING, encodings)]))
        // The handler decodes itself, because it counts the bytes.
        .no_gzip()
        .no_deflate()
        .no_brotli()
        .no_zstd();
    if let Some(silence) = silence {
        client = client.read_timeout(silence);
    }
    Ok(Arc::new(client.build().map_err(Error::other)?))
}

fn request(info: &HttpRequestInfo, url: &Url) -> Result<Request<Bytes>> {
    let wrong = |text: String| Error::new(ErrorKind::InvalidValue, text);
    let method = Method::from_bytes(info.method.as_bytes());
    let method = method.map_err(|_| wrong("The method of a request is not valid".to_owned()))?;
    let uri: Uri = url.as_str().parse().map_err(Error::other)?;
    let mut headers = HeaderMap::new();
    for (name, value) in &info.headers {
        // The error names the header and not its value.
        let parsed = HeaderName::from_bytes(name.as_bytes());
        let parsed = parsed.map_err(|_| wrong(format!("{name:?} is no name of a header")))?;
        let value = HeaderValue::from_str(value);
        let mut value = value.map_err(|_| wrong(format!("The header {name:?} is not valid")))?;
        value.set_sensitive(true);
        headers.insert(parsed, value);
    }
    let length = info.body.as_ref().map_or(0, String::len);
    check_headers(&headers, Some(length))?;
    if info.body.is_some() && !headers.contains_key(CONTENT_TYPE) {
        let kind = info.body_content_type.as_deref().unwrap_or("text/plain");
        let kind = HeaderValue::from_str(kind);
        let kind = kind.map_err(|_| wrong("The type of the body is not valid".to_owned()))?;
        headers.insert(CONTENT_TYPE, kind);
    }
    let body = info.body.clone().unwrap_or_default();
    let mut request = Request::new(Bytes::from(body));
    *request.method_mut() = method;
    *request.uri_mut() = uri;
    *request.headers_mut() = headers;
    Ok(request)
}

/// Refuses the headers that a definition must not choose. The length is the one of the body, when the caller knows it.
///
/// # Errors
///
/// `Host` would name another server behind the same address, past the list of the program. The other two would let the server read
/// the end of a request at another place than the client.
pub(crate) fn check_headers(headers: &HeaderMap, length: Option<usize>) -> Result<()> {
    let length = length.map(|length| length.to_string());
    let is_length = |value: &HeaderValue| length.as_ref().is_some_and(|length| value == length);
    let has_wrong_length = headers
        .get(CONTENT_LENGTH)
        .is_some_and(|value| !is_length(value));
    if headers.contains_key(HOST) || headers.contains_key(TRANSFER_ENCODING) || has_wrong_length {
        let text = "A definition cannot set the headers Host and Transfer-Encoding, or a wrong Content-Length";
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(())
}

fn failed(error: TransportError) -> Error {
    match error.kind() {
        TransportErrorKind::TooLong => decode::too_long(),
        TransportErrorKind::TimedOut => {
            Error::new(ErrorKind::TimedOut, error.to_string()).with_source(error)
        }
        _ => Error::other(error),
    }
}
