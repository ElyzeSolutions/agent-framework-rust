//! Reads JSON that is a little wrong. One odd value must not lose a whole answer.

use bytes::Bytes;
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize as _, Deserializer};
use serde_json::Value;
use serde_json::value::RawValue;

/// Reads a field. A value of another type counts as absent.
///
/// # Errors
///
/// The value is no JSON. Then something is lost, and the caller must know it.
pub(super) fn or_absent<'de, D, T>(source: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let text = <&RawValue>::deserialize(source)?.get();
    match serde_json::from_str(text) {
        Ok(value) => Ok(value),
        Err(_) => match serde_json::from_str::<Value>(text) {
            Ok(_) => Ok(None),
            Err(error) => Err(D::Error::custom(error)),
        },
    }
}

/// Writes a text again so that each reader takes it. `None` when it is no JSON at all.
///
/// Python reads all of these: half of a letter (`\ud83d` alone, when the service cuts an emoji in two), numbers without a value
/// (`-Infinity` as a probability), and one key two times (the last one counts).
pub(super) fn repaired(text: &[u8]) -> Option<Bytes> {
    let value: Value = serde_json::from_slice(&with_known_values(text)).ok()?;
    Some(value.to_string().into())
}

fn with_known_values(text: &[u8]) -> Vec<u8> {
    let mut found = Vec::with_capacity(text.len());
    let mut rest = text;
    let mut is_text = false;
    while let Some(first) = rest.first() {
        let (length, better) = match first {
            b'"' => {
                is_text = !is_text;
                (1, None)
            }
            b'\\' if is_text => escape(rest),
            b'N' | b'I' | b'-' if !is_text => number(rest),
            _ => (1, None),
        };
        let (old, next) = rest.split_at(length.min(rest.len()));
        found.extend_from_slice(better.unwrap_or(old));
        rest = next;
    }
    found
}

/// The length of what stands here, and what must replace it.
type Piece = (usize, Option<&'static [u8]>);

fn number(text: &[u8]) -> Piece {
    let names: [&[u8]; 3] = [b"NaN", b"Infinity", b"-Infinity"];
    let name = names.into_iter().find(|name| text.starts_with(name));
    name.map_or((1, None), |name| (name.len(), Some(b"null")))
}

fn escape(text: &[u8]) -> Piece {
    match unit(text) {
        Some(0xD800..=0xDBFF) if matches!(text.get(6..).and_then(unit), Some(0xDC00..=0xDFFF)) => {
            (12, None)
        }
        Some(0xD800..=0xDFFF) => (6, Some(br"\ufffd")),
        _ => (2, None),
    }
}

/// The number in `\u1234`.
fn unit(text: &[u8]) -> Option<u16> {
    let digits = text.strip_prefix(br"\u")?.get(..4)?;
    u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
}
