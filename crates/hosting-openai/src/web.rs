//! What the routers share.

use http::request::Parts;
use percent_encoding::percent_decode_str;

/// The fields behind the `?` of an address.
pub(crate) fn query(parts: &Parts) -> Vec<(String, String)> {
    let text = |part: &str| {
        let part = part.replace('+', " ");
        percent_decode_str(&part).decode_utf8_lossy().into_owned()
    };
    let fields = parts.uri.query().unwrap_or_default().split('&');
    let fields = fields.filter(|field| !field.is_empty());
    fields
        .map(|field| {
            let (key, value) = field.split_once('=').unwrap_or((field, ""));
            (text(key), text(value))
        })
        .collect()
}
