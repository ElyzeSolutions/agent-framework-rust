//! One call of the Functions host.

use std::collections::BTreeMap;
use std::fmt;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{HeaderMap, HeaderName, HeaderValue, Method};
use serde::Deserialize;
use serde_json::Value;

use crate::HttpRequest;

/// One call of the host: the values of the inputs. `Debug` shows only their names.
#[derive(Deserialize)]
pub(crate) struct Invocation {
    #[serde(rename = "Data")]
    data: JsonMap,
    #[serde(rename = "Metadata", default)]
    metadata: JsonMap,
}

impl Invocation {
    /// Reads the body of the call.
    ///
    /// # Errors
    ///
    /// The body is not the JSON of a Functions host.
    pub(crate) fn read(body: &[u8]) -> Result<Self> {
        // The text of the JSON error can have a part of the body.
        serde_json::from_slice(body).map_err(|_| invalid("The call of the host cannot be read."))
    }

    /// The text of an input. The host writes a text as JSON inside of a JSON text.
    ///
    /// # Errors
    ///
    /// The call has no such input.
    pub(crate) fn text(&self, name: &str) -> Result<String> {
        let value = self.data.get(name).filter(|value| !value.is_null());
        let value = value.ok_or_else(|| invalid(format!("The call has no input '{name}'.")))?;
        Ok(match value {
            Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| text.clone()),
            other => other.to_string(),
        })
    }

    /// The id of the orchestration that wants a step.
    pub(crate) fn instance(&self) -> Option<String> {
        match self.metadata.get("instanceId")? {
            Value::String(text) => {
                Some(serde_json::from_str(text).unwrap_or_else(|_| text.clone()))
            }
            _ => None,
        }
    }

    /// The request over HTTP that started the function.
    ///
    /// # Errors
    ///
    /// The call has no such input, or it is no request.
    pub(crate) fn request(&self, name: &str) -> Result<HttpRequest> {
        let value = self.data.get(name).cloned().unwrap_or_default();
        let wire: Wire = serde_json::from_value(value)
            .map_err(|_| invalid(format!("The input '{name}' is no request.")))?;
        wire.into_request()
    }
}

impl fmt::Debug for Invocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invocation")
            .field("inputs", &self.data.keys())
            .finish_non_exhaustive()
    }
}

/// A request as the host writes it.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Wire {
    url: String,
    method: String,
    #[serde(default)]
    query: Option<JsonMap>,
    #[serde(default)]
    headers: Option<JsonMap>,
    #[serde(default)]
    params: Option<JsonMap>,
    #[serde(default)]
    body: Value,
}

impl Wire {
    fn into_request(self) -> Result<HttpRequest> {
        let method = Method::from_bytes(self.method.as_bytes())
            .map_err(|_| invalid("The method of the request is not valid."))?;
        let headers = headers(self.headers.unwrap_or_default());
        let mut request = HttpRequest::new(method, self.url);
        request.body = body(self.body, &headers)?;
        request.headers = headers;
        request.query = texts(self.query.unwrap_or_default());
        request.route = texts(self.params.unwrap_or_default());
        Ok(request)
    }
}

fn texts(values: JsonMap) -> BTreeMap<String, String> {
    let texts = values.into_iter().filter_map(|(name, value)| match value {
        Value::Null => None,
        Value::String(text) => Some((name, text)),
        other => Some((name, other.to_string())),
    });
    texts.collect()
}

fn headers(values: JsonMap) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for (name, values) in values {
        let Ok(name) = HeaderName::from_bytes(name.as_bytes()) else {
            continue;
        };
        let values = match values {
            Value::Array(values) => values,
            value => vec![value],
        };
        for value in values.iter().filter_map(Value::as_str) {
            if let Ok(value) = HeaderValue::from_str(value) {
                headers.append(&name, value);
            }
        }
    }
    headers
}

fn body(body: Value, headers: &HeaderMap) -> Result<Bytes> {
    let text = match body {
        Value::Null => return Ok(Bytes::new()),
        Value::String(text) => text,
        other => other.to_string(),
    };
    // The host sends these types as bytes, and its JSON has bytes as base64.
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|kind| kind.to_str().ok());
    let kind = kind.unwrap_or_default().trim().to_ascii_lowercase();
    if kind.starts_with("application/octet-stream") || kind.starts_with("multipart/") {
        let bytes = STANDARD.decode(text);
        return bytes
            .map(Bytes::from)
            .map_err(|_| invalid("The body of the request is no base64."));
    }
    Ok(text.into())
}

fn invalid(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
