//! Requests and answers of `axum`.

mod body;
mod events;
mod owner;

use axum::body::Body;
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, StatusCode, header};
use serde_json::Value;

pub use body::{WebLimits, read_body, read_json};
pub use events::events;
pub use owner::OwnerRule;

use agent_framework_core::types::{Error, ErrorKind};

use crate::HostError;

/// The usual place of an agent among others: `/name/v1`. Nest the routes of its API there.
///
/// # Errors
///
/// The name has a sign that would change its meaning in an address. Choose the path yourself then.
pub fn agent_path(name: &str) -> Result<String, Error> {
    let is_plain = |sign: char| sign.is_ascii_alphanumeric() || "-_.~".contains(sign);
    let is_step = matches!(name, "" | "." | "..");
    if is_step || !name.chars().all(is_plain) {
        let text = format!("Agent name {name:?} contains characters invalid for URL routes.");
        return Err(Error::new(ErrorKind::InvalidValue, text));
    }
    Ok(format!("/{name}/v1"))
}

/// An answer with JSON.
#[must_use]
pub fn json(status: StatusCode, body: &Value) -> Response {
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    let kind = HeaderValue::from_static("application/json");
    response.headers_mut().insert(header::CONTENT_TYPE, kind);
    response
}

impl IntoResponse for HostError {
    fn into_response(self) -> Response {
        json(self.status, &self.to_json())
    }
}
