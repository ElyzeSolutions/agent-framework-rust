//! An MCP server that is reached over HTTP.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result as FrameworkResult;
use futures_util::stream::BoxStream;
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use reqwest::redirect::{Attempt, Policy};
use rmcp::model::ClientJsonRpcMessage;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::{
    SseError, StreamableHttpClient, StreamableHttpClientTransportConfig, StreamableHttpError,
    StreamableHttpPostResponse, StreamableHttpResponseLimits,
};
use sse_stream::Sse;

use super::http_errors::refusal;
use super::http_lists;
use crate::error::wrong_setting;
use crate::link::{LinkSetup, McpConnector, McpHost, McpLink, SharedHeaders, Target};
use crate::{McpError, Refusal, RefusalKind};

/// Changes the settings of the HTTP client, for example for a proxy or a certificate.
pub(crate) type ConfigureHttp =
    Arc<dyn Fn(reqwest::ClientBuilder) -> reqwest::ClientBuilder + Send + Sync>;

/// The most redirects for one request.
const MAX_REDIRECTS: usize = 10;

/// The most bytes of an error page that we read. We do not show it.
const MAX_ERROR_BYTES: usize = 4096;

pub(crate) struct HttpConnector {
    url: Arc<str>,
    target: Target,
    client: reqwest::Client,
}

impl HttpConnector {
    /// Checks the address. No request goes out.
    pub(crate) fn new(url: &str, configure: Option<&ConfigureHttp>) -> FrameworkResult<Self> {
        // The text of the error must not have the address: it can hold a secret.
        let parsed = reqwest::Url::parse(url)
            .map_err(|error| wrong_setting(format!("The MCP server URL is not valid: {error}.")))?;
        let is_http = matches!(parsed.scheme(), "http" | "https");
        let (Some(host), Some(port), true) =
            (parsed.host_str(), parsed.port_or_known_default(), is_http)
        else {
            return Err(wrong_setting(
                "The MCP server URL must have the scheme http or https, and a host.",
            ));
        };
        let target = Target::Http {
            origin: parsed.origin().ascii_serialization(),
            // An address of IPv6 is in brackets only in a URL.
            host: host.trim_matches(['[', ']']).to_owned(),
            port,
        };
        let mut builder = reqwest::Client::builder();
        if let Some(configure) = configure {
            builder = configure(builder);
        }
        // Set last, so no setting of the program can send the headers of a person to another server.
        let client = builder
            .redirect(Policy::custom(same_origin))
            .build()
            .map_err(|error| wrong_setting(format!("The HTTP client cannot be built: {error}")))?;
        Ok(Self {
            url: url.into(),
            target,
            client,
        })
    }

    async fn open(&self, setup: LinkSetup) -> Result<Arc<dyn McpLink>, McpError> {
        let config = StreamableHttpClientTransportConfig::with_uri(Arc::clone(&self.url))
            .max_json_response_size(setup.max_response_bytes)
            .max_sse_event_size(setup.max_response_bytes)
            .max_error_response_size(MAX_ERROR_BYTES);
        let client = PersonClient {
            client: self.client.clone(),
            headers: setup.headers.clone(),
            host: Arc::clone(&setup.host),
        };
        let transport = StreamableHttpClientTransport::with_client(client, config);
        super::open(transport, &setup).await
    }
}

impl McpConnector for HttpConnector {
    fn target(&self) -> &Target {
        &self.target
    }

    fn connect(&self, setup: LinkSetup) -> BoxFuture<'_, Result<Arc<dyn McpLink>, McpError>> {
        Box::pin(self.open(setup))
    }
}

/// Follows a redirect only to the same scheme, host and port, and only if the message stays the same.
fn same_origin(attempt: Attempt<'_>) -> reqwest::redirect::Action {
    let keeps_message = matches!(
        attempt.status(),
        StatusCode::TEMPORARY_REDIRECT | StatusCode::PERMANENT_REDIRECT
    );
    let first = attempt.previous().first();
    let is_same = first.is_some_and(|first| first.origin() == attempt.url().origin());
    if !keeps_message || !is_same || attempt.previous().len() > MAX_REDIRECTS {
        return attempt.error("this redirect is not allowed");
    }
    attempt.follow()
}

/// The HTTP client of one person. It reads the headers of the person before each request.
///
/// When the server refuses them, it asks the program for new ones and sends the request one more time. The server did not do the work, so this
/// is safe for each request.
#[derive(Clone)]
struct PersonClient {
    client: reqwest::Client,
    headers: SharedHeaders,
    host: Arc<dyn McpHost>,
}

type Headers = HashMap<HeaderName, HeaderValue>;
type ClientError = StreamableHttpError<reqwest::Error>;
type ClientResult<T> = Result<T, ClientError>;

/// Of the address only scheme, host and port stay in the error: `rmcp` writes the error into the log, and the rest can hold a key.
fn without_keys(error: ClientError) -> ClientError {
    let StreamableHttpError::Client(error) = error else {
        return error;
    };
    let origin = error.url().map(|url| url.origin().ascii_serialization());
    let origin = origin.and_then(|origin| reqwest::Url::parse(&origin).ok());
    let error = error.without_url();
    StreamableHttpError::Client(match origin {
        Some(origin) => error.with_url(origin),
        None => error,
    })
}

impl PersonClient {
    /// After an answer to the headers `sent`: true when there are new ones and the request may go out one more time.
    ///
    /// There is one new try for each kind of refusal: an old token first, and then missing rights. `asked` has the kinds so far.
    async fn has_new_headers(
        &self,
        refusal: Option<Refusal>,
        sent: HeaderMap,
        asked: &mut HashSet<RefusalKind>,
    ) -> bool {
        let Some(refusal) = refusal else {
            return false;
        };
        asked.insert(refusal.kind) && self.host.renew_headers(&refusal.of(sent)).await
    }
}

impl PersonClient {
    async fn post_once(
        &self,
        uri: &Arc<str>,
        message: &ClientJsonRpcMessage,
        session_id: Option<&Arc<str>>,
        token: Option<&String>,
        headers: Headers,
        limits: StreamableHttpResponseLimits,
    ) -> ClientResult<StreamableHttpPostResponse> {
        let token = token.cloned();
        if http_lists::asks_for_definitions(message) {
            let session_id = session_id.map(AsRef::as_ref);
            return http_lists::post(
                &self.client,
                uri,
                message,
                session_id,
                token,
                headers,
                limits,
            )
            .await;
        }
        self.client
            .post_message_with_response_limits(
                Arc::clone(uri),
                message.clone(),
                session_id.cloned(),
                token,
                headers,
                limits,
            )
            .await
    }
}

/// The headers of the SDK win: they belong to the protocol.
fn join(person: &HeaderMap, protocol: Headers) -> Headers {
    let mut headers = Headers::new();
    for (name, value) in person {
        headers.insert(name.clone(), value.clone());
    }
    headers.extend(protocol);
    headers
}

impl StreamableHttpClient for PersonClient {
    type Error = reqwest::Error;

    async fn post_message(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        headers: Headers,
    ) -> ClientResult<StreamableHttpPostResponse> {
        let limits = StreamableHttpResponseLimits::default();
        self.post_message_with_response_limits(
            uri,
            message,
            session_id,
            auth_header,
            headers,
            limits,
        )
        .await
    }

    async fn post_message_with_response_limits(
        &self,
        uri: Arc<str>,
        message: ClientJsonRpcMessage,
        session_id: Option<Arc<str>>,
        auth_header: Option<String>,
        headers: Headers,
        limits: StreamableHttpResponseLimits,
    ) -> ClientResult<StreamableHttpPostResponse> {
        let mut asked = HashSet::new();
        loop {
            let person = self.headers.get();
            let sent = self.post_once(
                &uri,
                &message,
                session_id.as_ref(),
                auth_header.as_ref(),
                join(&person, headers.clone()),
                limits,
            );
            let result = sent.await.map_err(without_keys);
            let refusal = result.as_ref().err().and_then(refusal);
            if !self.has_new_headers(refusal, person, &mut asked).await {
                return result;
            }
        }
    }

    async fn delete_session(
        &self,
        uri: Arc<str>,
        session_id: Arc<str>,
        auth_header: Option<String>,
        headers: Headers,
    ) -> ClientResult<()> {
        // It is only a wish at the end of a connection. Nobody is asked to sign in for it.
        let headers = join(&self.headers.get(), headers);
        self.client
            .delete_session(uri, session_id, auth_header, headers)
            .await
            .map_err(without_keys)
    }

    async fn get_stream(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        headers: Headers,
    ) -> ClientResult<BoxStream<'static, Result<Sse, SseError>>> {
        let limit = StreamableHttpResponseLimits::default().max_sse_event_size;
        self.get_stream_with_max_sse_event_size(
            uri,
            session_id,
            last_event_id,
            auth_header,
            headers,
            limit,
        )
        .await
    }

    async fn get_stream_with_max_sse_event_size(
        &self,
        uri: Arc<str>,
        session_id: Option<Arc<str>>,
        last_event_id: Option<String>,
        auth_header: Option<String>,
        headers: Headers,
        limit: usize,
    ) -> ClientResult<BoxStream<'static, Result<Sse, SseError>>> {
        let mut asked = HashSet::new();
        loop {
            let person = self.headers.get();
            let result = self
                .client
                .get_stream_with_max_sse_event_size(
                    Arc::clone(&uri),
                    session_id.clone(),
                    last_event_id.clone(),
                    auth_header.clone(),
                    join(&person, headers.clone()),
                    limit,
                )
                .await
                .map(http_lists::keep)
                .map_err(without_keys);
            let refusal = result.as_ref().err().and_then(refusal);
            if !self.has_new_headers(refusal, person, &mut asked).await {
                return result;
            }
        }
    }
}
