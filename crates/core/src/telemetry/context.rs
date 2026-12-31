//! The place of a span in a trace, as a text that another process can read.

use serde::{Deserialize, Serialize};

/// Where a span is, in the form of the header `traceparent` of the W3C.
///
/// A message between two steps carries it, so the span of the second step can point to the span that sent the message, also in another
/// process. It holds only random numbers. A text that is no such place is no error: then there is only no link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TraceContext {
    /// For example `00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01`.
    pub traceparent: String,
}

impl TraceContext {
    /// The place of the span with these numbers. `sampled` says that the span is kept.
    #[must_use]
    pub fn new(trace_id: u128, span_id: u64, sampled: bool) -> Self {
        let flags = u8::from(sampled);
        Self {
            traceparent: format!("00-{trace_id:032x}-{span_id:016x}-{flags:02x}"),
        }
    }

    /// The place from the text of a `traceparent` header. The text is not checked here: [`ids`](Self::ids) gives `None` for a wrong one.
    pub fn from_header(traceparent: impl Into<String>) -> Self {
        Self {
            traceparent: traceparent.into(),
        }
    }

    /// The number of the trace, the number of the span, and whether the span is kept. `None` when the text is no such place.
    #[must_use]
    pub fn ids(&self) -> Option<(u128, u64, bool)> {
        let mut parts = self.traceparent.split('-');
        let version = u8::try_from(hex(parts.next()?, 2)?).ok()?;
        let trace = hex(parts.next()?, 32)?;
        let span = u64::try_from(hex(parts.next()?, 16)?).ok()?;
        let flags = hex(parts.next()?, 2)?;
        // Only a later version can have more parts.
        let is_known = version != 0xff && (version != 0 || parts.next().is_none());
        (is_known && trace != 0 && span != 0).then_some((trace, span, flags & 1 == 1))
    }
}

/// Reads a number with exactly this many digits.
fn hex(text: &str, digits: usize) -> Option<u128> {
    let is_hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if text.len() != digits || !text.bytes().all(is_hex) {
        return None;
    }
    u128::from_str_radix(text, 16).ok()
}
