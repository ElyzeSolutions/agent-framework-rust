//! One message of an event stream.

use std::fmt;

use bytes::{Buf as _, Bytes};
use serde_json::Value;

use crate::frame_reader::{CHECKSUM, LONGEST, PRELUDE, crc};

/// The type of a header that has a text.
const TEXT: u8 = 7;

/// Bytes that are no event stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrokenFrame(pub(crate) &'static str);

impl fmt::Display for BrokenFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a frame of the event stream is broken: {}", self.0)
    }
}

impl std::error::Error for BrokenFrame {}

/// One message of an event stream: its headers and its data.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Frame {
    /// The headers that are texts, in their order. No service sends others.
    pub headers: Vec<(String, String)>,
    /// The data. For the models it is JSON.
    pub payload: Bytes,
}

/// The service stopped the stream with an error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Failure {
    /// The name of the error, for example `throttlingException`.
    pub code: String,
    /// What the service says about it.
    pub message: String,
}

impl Frame {
    /// A message for a test or for a gateway.
    pub fn new(
        headers: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>,
        payload: impl Into<Bytes>,
    ) -> Self {
        let headers = headers.into_iter();
        Self {
            headers: headers
                .map(|(name, value)| (name.into(), value.into()))
                .collect(),
            payload: payload.into(),
        }
    }

    /// An event with JSON data.
    pub fn event(name: impl Into<String>, payload: &Value) -> Self {
        let headers = [
            (":event-type", name.into()),
            (":content-type", "application/json".to_owned()),
            (":message-type", "event".to_owned()),
        ];
        Self::new(headers, payload.to_string())
    }

    /// The value of a header.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut all = self.headers.iter();
        all.find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// The name of the event.
    #[must_use]
    pub fn event_type(&self) -> Option<&str> {
        self.header(":event-type")
    }

    /// The error in this message, when it is no event. The service sends nothing after it.
    #[must_use]
    pub fn failure(&self) -> Option<Failure> {
        let kind = self.header(":message-type").unwrap_or("event");
        if kind == "event" {
            return None;
        }
        let code = self.header(":exception-type");
        let code = code.or_else(|| self.header(":error-code")).unwrap_or(kind);
        let body: Value = serde_json::from_slice(&self.payload).unwrap_or_default();
        let message = body.get("message").or_else(|| body.get("Message"));
        let message = message.and_then(Value::as_str);
        let message = message.or_else(|| self.header(":error-message"));
        Some(Failure {
            code: code.to_owned(),
            message: message.unwrap_or_default().to_owned(),
        })
    }

    /// Writes the message with its lengths and checksums.
    ///
    /// # Errors
    ///
    /// A header or the whole message is longer than the format allows.
    pub fn to_bytes(&self) -> Result<Bytes, BrokenFrame> {
        let long = |_| BrokenFrame("a header is too long");
        let mut head = Vec::new();
        for (name, value) in &self.headers {
            head.push(u8::try_from(name.len()).map_err(long)?);
            head.extend_from_slice(name.as_bytes());
            head.push(TEXT);
            head.extend_from_slice(&u16::try_from(value.len()).map_err(long)?.to_be_bytes());
            head.extend_from_slice(value.as_bytes());
        }
        let all = PRELUDE + head.len() + self.payload.len() + CHECKSUM;
        let number = |length: usize| u32::try_from(length).ok().filter(|_| all <= LONGEST);
        let (Some(whole), Some(headers)) = (number(all), number(head.len())) else {
            return Err(BrokenFrame("it is too long"));
        };
        let mut out = Vec::with_capacity(all);
        out.extend_from_slice(&whole.to_be_bytes());
        out.extend_from_slice(&headers.to_be_bytes());
        out.extend_from_slice(&crc(&out).to_be_bytes());
        out.extend_from_slice(&head);
        out.extend_from_slice(&self.payload);
        out.extend_from_slice(&crc(&out).to_be_bytes());
        Ok(out.into())
    }
}

/// The data can be private, so only its size is shown.
impl fmt::Debug for Frame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frame")
            .field("event_type", &self.event_type())
            .field("payload_bytes", &self.payload.len())
            .finish_non_exhaustive()
    }
}

/// Reads the headers that are texts and goes over the others. `None`: a header does not end where it must.
pub(crate) fn texts(mut rest: Bytes) -> Option<Vec<(String, String)>> {
    let take = |rest: &mut Bytes, count: usize| (rest.len() >= count).then(|| rest.split_to(count));
    let text = |bytes: &Bytes| String::from_utf8_lossy(bytes).into_owned();
    let mut found = Vec::new();
    while !rest.is_empty() {
        let name = usize::from(rest.get_u8());
        let name = take(&mut rest, name)?;
        let kind = take(&mut rest, 1)?.get_u8();
        let count = match kind {
            0 | 1 => 0,
            2 => 1,
            3 => 2,
            4 => 4,
            5 | 8 => 8,
            6 | TEXT => usize::from(take(&mut rest, 2)?.get_u16()),
            9 => 16,
            _ => return None,
        };
        let value = take(&mut rest, count)?;
        if kind == TEXT {
            found.push((text(&name), text(&value)));
        }
    }
    Some(found)
}
