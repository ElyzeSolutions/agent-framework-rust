//! A server knows the headers of the person, and it can write them into its texts. They must not go on from there.

use http::{HeaderMap, HeaderName, header};
use serde_json::Value;

use crate::McpError;

/// A shorter value, for example `1`, is no secret, and to take it out would spoil the text.
const SHORTEST: usize = 6;
/// The same for an error and a header that is not for a sign-in. Its value can be a usual word that the error needs, for example a region.
const SHORTEST_OTHER: usize = 16;

/// The text with a mark in place of each part of a header, for example of the token after `Bearer` and of each value of a cookie.
pub(crate) fn without_values(text: &str, headers: &HeaderMap) -> String {
    hide(text, headers, |_| SHORTEST)
}

fn hide(text: &str, headers: &HeaderMap, shortest: impl Fn(&HeaderName) -> usize) -> String {
    let values = headers
        .iter()
        .filter_map(|(name, value)| Some((shortest(name), value.to_str().ok()?)));
    let words = values.flat_map(|(shortest, value)| {
        let words = value.split([' ', '\t', ';', ',', '"']);
        words.map(move |word| (shortest, word))
    });
    let parts = words.flat_map(|(shortest, word)| {
        let value = word.split_once('=').map(|(_, value)| value);
        let parts = [Some(word), value].into_iter().flatten();
        parts.filter(move |part| part.len() >= shortest)
    });
    // The name of a scheme is no secret.
    let mut secrets: Vec<&str> = parts
        .filter(|part| !part.eq_ignore_ascii_case("bearer"))
        .collect();
    // A long one can have a short one in it, and must not stay as a rest.
    secrets.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    let secrets = secrets.into_iter();
    secrets.fold(text.to_owned(), |text, secret| text.replace(secret, "***"))
}

impl McpError {
    /// The error without the values of these headers in the texts of the server. It can go to a model.
    pub(crate) fn without(mut self, headers: &HeaderMap) -> Self {
        let clean = |text: &mut String| {
            *text = hide(text, headers, |name| {
                let is_sign_in = *name == header::AUTHORIZATION
                    || *name == header::PROXY_AUTHORIZATION
                    || *name == header::COOKIE;
                if is_sign_in { SHORTEST } else { SHORTEST_OTHER }
            });
        };
        match &mut self {
            Self::Rpc { message, data, .. } => {
                clean(message);
                if let Some(data) = data {
                    each_text(data, &clean);
                }
            }
            Self::SignInNeeded { challenge } | Self::Forbidden { challenge } => {
                if let Some(challenge) = challenge {
                    clean(challenge);
                }
            }
            Self::Other(text) => clean(text),
            _ => {}
        }
        self
    }
}

fn each_text(value: &mut Value, change: &impl Fn(&mut String)) {
    match value {
        Value::String(text) => change(text),
        Value::Array(parts) => parts.iter_mut().for_each(|part| each_text(part, change)),
        Value::Object(parts) => parts.values_mut().for_each(|part| each_text(part, change)),
        _ => {}
    }
}
