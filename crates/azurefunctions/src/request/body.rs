//! The body of a request to an agent, and the form of the answer.

use agent_framework_core::types::JsonMap;
use http::StatusCode;
use http::header::{ACCEPT, CONTENT_TYPE};
use serde_json::Value;

use super::HttpRequest;
use crate::RequestError;

const JSON: &str = "application/json";

/// The form of an answer over HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum AnswerFormat {
    /// A JSON object with all fields.
    #[default]
    Json,
    /// Only the text. The session is in a header.
    Text,
}

impl AnswerFormat {
    /// The name in a request to the agent.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Text => "text",
        }
    }
}

/// The body in its parts.
pub(super) struct Body {
    /// The fields of a JSON body.
    pub(super) fields: JsonMap,
    pub(super) message: String,
    pub(super) format: AnswerFormat,
}

pub(super) fn read(request: &HttpRequest, limit: usize) -> Result<Body, RequestError> {
    check_size(request, limit)?;
    if !has_json(request) {
        let format = if wants_json(request) {
            AnswerFormat::Json
        } else {
            AnswerFormat::Text
        };
        return Ok(Body {
            fields: JsonMap::new(),
            message: String::from_utf8_lossy(&request.body).trim().to_owned(),
            format,
        });
    }
    // The text of the JSON error can have a part of the body.
    let fields = match serde_json::from_slice(&request.body) {
        Ok(Value::Object(fields)) => fields,
        Ok(_) => {
            return Err(RequestError::new(
                "Invalid JSON payload. Expected an object.",
            ));
        }
        Err(_) => return Err(RequestError::new("Invalid JSON")),
    };
    let message = match fields.get("message") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    };
    Ok(Body {
        fields,
        message,
        format: AnswerFormat::Json,
    })
}

/// The scheduler keeps each request, so a large one is refused before it goes there.
pub(super) fn check_size(request: &HttpRequest, limit: usize) -> Result<(), RequestError> {
    if request.body.len() <= limit {
        return Ok(());
    }
    Err(RequestError::with_status(
        format!("The body has more than {limit} bytes."),
        StatusCode::PAYLOAD_TOO_LARGE,
    ))
}

fn has_json(request: &HttpRequest) -> bool {
    let kind = request.headers.get(CONTENT_TYPE);
    let kind = kind.and_then(|value| value.to_str().ok());
    kind.map(media_type)
        .is_some_and(|kind| kind == JSON || kind.ends_with("+json"))
}

fn wants_json(request: &HttpRequest) -> bool {
    let values = request.headers.get_all(ACCEPT).iter();
    let mut kinds = values
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','));
    kinds.any(|kind| media_type(kind) == JSON)
}

fn media_type(text: &str) -> String {
    let kind = text.split(';').next().unwrap_or_default();
    kind.trim().to_ascii_lowercase()
}
