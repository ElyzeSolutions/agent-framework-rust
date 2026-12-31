//! What `Debug` shows of values that can hold a secret.
//!
//! A program writes `{:?}` into its log without a second thought. So an address loses the parts that can hold a key, and the text of
//! an error of a tool does not appear.

use std::fmt;

use serde_json::Value;

/// Shows an address without its user, its query and its fragment: a signed address is a key. Of a `data:` address only the head and
/// the length stay.
///
/// ```
/// # use agent_framework_types::ShownUri;
/// let address = ShownUri("https://user:key@files.example/a.png?sig=key");
/// assert_eq!(format!("{address:?}"), "\"https://***@files.example/a.png?***\"");
/// ```
#[derive(Clone, Copy)]
pub struct ShownUri<'a>(pub &'a str);

impl fmt::Debug for ShownUri<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let uri = self.0;
        let is_data = uri
            .get(..5)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"));
        if is_data {
            let head = uri.split_once(',').map_or("data:", |(head, _)| head);
            return write!(f, "\"{},...\" ({} bytes)", head.escape_debug(), uri.len());
        }
        let end = uri.find(['?', '#']).unwrap_or(uri.len());
        let (address, rest) = uri.split_at(end);
        let start = address.find("//").map_or(0, |start| start + 2);
        let (scheme, address) = address.split_at(start);
        // Only the part before the first slash can have a user.
        let host_end = address.find(['/', '\\']).unwrap_or(address.len());
        let (host, path) = address.split_at(host_end);
        let (user, host) = match host.rsplit_once('@') {
            Some((_, host)) if !scheme.is_empty() => ("***@", host),
            _ => ("", host),
        };
        let mark = match rest.chars().next() {
            Some('?') => "?***",
            Some(_) => "#***",
            None => "",
        };
        write!(f, "{:?}", format!("{scheme}{user}{host}{path}{mark}"))
    }
}

/// Shows JSON, and each text in it that is an address as [`ShownUri`].
pub(crate) struct ShownJson<'a>(pub(crate) &'a Value);

impl fmt::Debug for ShownJson<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Value::String(text) if text.contains("://") => ShownUri(text).fmt(f),
            Value::Array(items) => f.debug_list().entries(items.iter().map(ShownJson)).finish(),
            Value::Object(fields) => {
                let fields = fields.iter().map(|(key, value)| (key, ShownJson(value)));
                f.debug_map().entries(fields).finish()
            }
            other => other.fmt(f),
        }
    }
}
