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

use crate::HostError;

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
