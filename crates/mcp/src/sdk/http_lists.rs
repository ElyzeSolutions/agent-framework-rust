//! Asks for a list over HTTP, and keeps the complete definitions.
//!
//! The HTTP client of the SDK gives only its own types. So this request goes out here, with the same rules as there.

use std::borrow::Cow;
use std::collections::HashMap;
use std::future::ready;

use futures_util::stream::BoxStream;
use futures_util::{StreamExt as _, TryStreamExt as _};
use http::header::{ACCEPT, CONTENT_TYPE, RETRY_AFTER, WWW_AUTHENTICATE};
use http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use rmcp::model::{ClientJsonRpcMessage, ClientRequest, ServerJsonRpcMessage};
use rmcp::transport::streamable_http_client::{
    AuthRequiredError, HttpStatusError, InsufficientScopeError, SseError, StreamableHttpError,
    StreamableHttpPostResponse, StreamableHttpResponseLimits,
};
use sse_stream::{Sse, SseStream};

use super::definitions;

type Error = StreamableHttpError<reqwest::Error>;
type Events = BoxStream<'static, Result<Sse, SseError>>;

const SESSION_ID: &str = "mcp-session-id";
const JSON: &str = "application/json";
const EVENTS: &str = "text/event-stream";

/// The headers that belong to the protocol.
const RESERVED: [&str; 3] = ["accept", SESSION_ID, "last-event-id"];

/// True for a request whose answer has definitions.
pub(super) fn asks_for_definitions(message: &ClientJsonRpcMessage) -> bool {
    let ClientJsonRpcMessage::Request(request) = message else {
        return false;
    };
    matches!(
        request.request,
        ClientRequest::ListToolsRequest(_) | ClientRequest::ListPromptsRequest(_)
    )
}

/// Sends the request and reads the answer.
pub(super) async fn post(
    client: &reqwest::Client,
    uri: &str,
    message: &ClientJsonRpcMessage,
    session_id: Option<&str>,
    token: Option<String>,
    headers: HashMap<HeaderName, HeaderValue>,
    limits: StreamableHttpResponseLimits,
) -> Result<StreamableHttpPostResponse, Error> {
    let mut request = client.post(uri).header(ACCEPT, format!("{EVENTS}, {JSON}"));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    for (name, value) in headers {
        if RESERVED.contains(&name.as_str()) {
            return Err(Error::ReservedHeaderConflict(name.to_string()));
        }
        request = request.header(name, value);
    }
    if let Some(id) = session_id {
        request = request.header(SESSION_ID, id);
    }
    let content = serde_json::to_vec(message).map_err(|error| {
        Error::UnexpectedServerResponse(Cow::Owned(format!("the request is no JSON: {error}")))
    })?;
    let request = request.header(CONTENT_TYPE, JSON).body(content);
    let response = request.send().await?;
    let status = response.status();
    if let Some(error) = refused(status, response.headers())? {
        return Err(error);
    }
    if matches!(status, StatusCode::ACCEPTED | StatusCode::NO_CONTENT) {
        return Ok(StreamableHttpPostResponse::Accepted);
    }
    if status == StatusCode::NOT_FOUND && session_id.is_some() {
        return Err(Error::SessionExpired);
    }
    let kind = text(response.headers(), CONTENT_TYPE);
    let is = |expected: &str| {
        let essence = kind.as_deref().and_then(|kind| kind.split(';').next());
        essence.is_some_and(|essence| essence.trim().eq_ignore_ascii_case(expected))
    };
    if !status.is_success() {
        let error = failure(status, response.headers());
        let has_reason = !matches!(
            status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS
        );
        if has_reason && is(JSON) {
            // The server can say in the protocol what is wrong.
            let body = body(response, limits.max_json_response_size).await;
            let message = body
                .ok()
                .and_then(|body| serde_json::from_slice(&body).ok());
            if let Some(message @ ServerJsonRpcMessage::Error(_)) = message {
                return Ok(StreamableHttpPostResponse::Json(message, None));
            }
        }
        return Err(error);
    }
    let session = text(response.headers(), SESSION_ID);
    if is(EVENTS) {
        let events = events(response, limits.max_sse_event_size);
        return Ok(StreamableHttpPostResponse::Sse(events, session));
    }
    if !is(JSON) {
        return Err(Error::UnexpectedContentType(kind));
    }
    let body = body(response, limits.max_json_response_size).await?;
    let message = serde_json::from_slice(&body).and_then(|mut message| {
        definitions::keep(&mut message);
        serde_json::from_value(message)
    });
    match message {
        Ok(message) => Ok(StreamableHttpPostResponse::Json(message, session)),
        Err(error) => Err(Error::UnexpectedServerResponse(Cow::Owned(format!(
            "could not parse the JSON of the list: {error}"
        )))),
    }
}

/// Keeps the complete definitions in the events of a stream.
pub(super) fn keep(events: Events) -> Events {
    let kept = events.map_ok(|mut event| {
        let data = event.data.as_deref();
        if let Some(data) = data.and_then(definitions::keep_in_text) {
            event.data = Some(data);
        }
        event
    });
    kept.boxed()
}

/// The error when the server refused the headers and says what it wants.
fn refused(status: StatusCode, headers: &HeaderMap) -> Result<Option<Error>, Error> {
    if !matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Ok(None);
    }
    let Some(challenge) = headers.get(WWW_AUTHENTICATE) else {
        return Ok(None);
    };
    let challenge = challenge.to_str().map_err(|_| {
        Error::UnexpectedServerResponse("invalid www-authenticate header value".into())
    })?;
    let challenge = challenge.to_owned();
    Ok(Some(if status == StatusCode::UNAUTHORIZED {
        Error::AuthRequired(AuthRequiredError::new(challenge))
    } else {
        // We read the scope out of the challenge.
        Error::InsufficientScope(InsufficientScopeError::new(challenge, None))
    }))
}

/// The error for a status. It never has the body: a server can write anything there.
fn failure(status: StatusCode, headers: &HeaderMap) -> Error {
    if status == StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        let after = text(headers, RETRY_AFTER);
        return Error::HttpStatus(HttpStatusError::new(status.as_u16(), after));
    }
    Error::UnexpectedServerResponse(Cow::Owned(format!("HTTP {status}")))
}

fn text(headers: &HeaderMap, name: impl http::header::AsHeaderName) -> Option<String> {
    let value = std::str::from_utf8(headers.get(name)?.as_bytes()).ok()?;
    Some(value.to_owned())
}

async fn body(mut response: reqwest::Response, max_size: usize) -> Result<Vec<u8>, Error> {
    let too_large = || Error::ResponseBodyTooLarge { max_size };
    let length = response.content_length().unwrap_or(0);
    if usize::try_from(length).map_or(true, |length| length > max_size) {
        return Err(too_large());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if chunk.len() > max_size - body.len() {
            return Err(too_large());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

#[derive(Debug, thiserror::Error)]
enum Broken {
    #[error("an event is longer than {0} bytes")]
    TooLong(usize),
    #[error(transparent)]
    Client(reqwest::Error),
}

/// Reads events with a size limit. The stream ends with the first error.
fn events(response: reqwest::Response, max_size: usize) -> Events {
    let mut room = Some(Room::new(max_size));
    let bytes = response.bytes_stream().scan((), move |(), chunk| {
        let Some(open) = &mut room else {
            return ready(None);
        };
        let chunk = match chunk {
            Ok(chunk) if open.takes(chunk.as_ref()) => Ok(chunk),
            Ok(_) => Err(Broken::TooLong(max_size)),
            Err(error) => Err(Broken::Client(error.without_url())),
        };
        if chunk.is_err() {
            room = None;
        }
        ready(Some(chunk))
    });
    keep(SseStream::from_bytes_stream(bytes).boxed())
}

/// Counts the bytes of the open event. Comments do not count when their line is over.
struct Room {
    max_size: usize,
    event: usize,
    line: usize,
    is_comment: bool,
    after_return: bool,
}

impl Room {
    const fn new(max_size: usize) -> Self {
        Self {
            max_size,
            event: 0,
            line: 0,
            is_comment: false,
            after_return: false,
        }
    }

    fn takes(&mut self, bytes: &[u8]) -> bool {
        bytes.iter().all(|byte| {
            let is_rest_of_end = *byte == b'\n' && self.after_return;
            self.after_return = *byte == b'\r';
            if is_rest_of_end {
                return true;
            }
            if matches!(byte, b'\n' | b'\r') {
                if self.line == 0 {
                    self.event = 0;
                } else if self.is_comment {
                    self.event -= self.line;
                }
                self.line = 0;
                return true;
            }
            if self.line == 0 {
                self.is_comment = *byte == b':';
            }
            self.line += 1;
            self.event += 1;
            self.event <= self.max_size
        })
    }
}
