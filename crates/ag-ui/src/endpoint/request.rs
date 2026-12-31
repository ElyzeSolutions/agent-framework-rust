//! From the request to its input, and the answer when that is not possible.

use std::sync::Arc;

use bytes::Bytes;
use http::request::Parts;
use http::{HeaderName, HeaderValue, Response, StatusCode, header};
use serde_json::json;

use super::Frames;
use crate::protocol::RunInput;

/// A request whose caller is not known yet.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Caller {
    /// The head of the request. The extensions have what the layers of the program left, for example who signed in.
    pub parts: Parts,
    /// The body. All of it comes from the client: an id in it is no proof of anything.
    pub input: Arc<RunInput>,
}

/// An answer without a run.
#[derive(Debug, Clone)]
pub struct Refusal {
    status: StatusCode,
    text: String,
    headers: Vec<(HeaderName, HeaderValue)>,
}

impl Refusal {
    /// A refusal with a status and a text. The caller sees the text.
    pub fn new(status: StatusCode, text: impl Into<String>) -> Self {
        Self {
            status,
            text: text.into(),
            headers: Vec::new(),
        }
    }

    /// One more header, for example `WWW-Authenticate`.
    #[must_use]
    pub fn header(mut self, name: HeaderName, value: HeaderValue) -> Self {
        self.headers.push((name, value));
        self
    }

    /// The status.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        self.status
    }

    pub(super) fn into_response(self) -> Response<Frames> {
        let body = json!({"detail": self.text}).to_string();
        let mut response = Response::new(Frames::whole(body));
        *response.status_mut() = self.status;
        let json = HeaderValue::from_static("application/json");
        let headers = response.headers_mut();
        headers.insert(header::CONTENT_TYPE, json);
        headers.extend(self.headers);
        response
    }
}

pub(super) fn too_large() -> Refusal {
    Refusal::new(StatusCode::PAYLOAD_TOO_LARGE, "The body is too large.")
}

pub(super) fn read(parts: &Parts, body: &Bytes, max: usize) -> Result<RunInput, Refusal> {
    // A form of another website can send a text without a question of the browser, but not JSON.
    if !is_json(parts) {
        let text = "The content type must be application/json.";
        return Err(Refusal::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, text));
    }
    if body.len() > max {
        return Err(too_large());
    }
    serde_json::from_slice(body).map_err(|error| {
        let text = format!("The body is no AG-UI request: {error}");
        Refusal::new(StatusCode::UNPROCESSABLE_ENTITY, text)
    })
}

/// `application/json`, or a type such as `application/problem+json`.
fn is_json(parts: &Parts) -> bool {
    let kind = parts.headers.get(header::CONTENT_TYPE);
    let Some(kind) = kind.and_then(|kind| kind.to_str().ok()) else {
        return false;
    };
    let kind = kind.split(';').next().unwrap_or_default().trim();
    let Some((family, name)) = kind.split_once('/') else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    family.eq_ignore_ascii_case("application") && (name == "json" || name.ends_with("+json"))
}
