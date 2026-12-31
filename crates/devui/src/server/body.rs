//! Reads the parts of a request.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::web::{WebLimits, read_body, read_json};
use axum::extract::Request;
use http::Uri;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde_json::Value;

use crate::refusal::Answer;

/// All letters that have a meaning in an address.
const NOT_PLAIN: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Reads a JSON body.
pub(super) async fn json(request: Request, limits: &WebLimits) -> Answer<Value> {
    let (parts, body) = request.into_parts();
    Ok(read_json(&parts, body, limits).await?)
}

/// Reads an object. An empty body is an empty object.
pub(super) async fn object(request: Request, limits: &WebLimits) -> Answer<JsonMap> {
    let (parts, body) = request.into_parts();
    let bytes = read_body(&parts, body, limits).await?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(JsonMap::new());
    }
    Ok(read_json(&parts, bytes.into(), limits).await?)
}

fn decode(text: &str) -> String {
    let text = text.replace('+', " ");
    percent_decode_str(&text).decode_utf8_lossy().into_owned()
}

/// A value of the question in an address.
pub(crate) fn query(uri: &Uri, name: &str) -> Option<String> {
    let mut pairs = uri.query()?.split('&');
    pairs.find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (decode(key) == name).then(|| decode(value))
    })
}

/// The question with another value for this name. The other pairs stay as they are.
pub(crate) fn with_query(question: &str, name: &str, value: &str) -> String {
    let value = utf8_percent_encode(value, NOT_PLAIN);
    let mut is_done = false;
    let pairs = question.split('&').filter(|pair| !pair.is_empty());
    let mut pairs: Vec<String> = pairs
        .filter_map(|pair| {
            if decode(pair.split('=').next().unwrap_or_default()) != name {
                return Some(pair.to_owned());
            }
            let is_first = !std::mem::replace(&mut is_done, true);
            is_first.then(|| format!("{name}={value}"))
        })
        .collect();
    if !is_done {
        pairs.push(format!("{name}={value}"));
    }
    pairs.join("&")
}
