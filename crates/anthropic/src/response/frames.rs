//! Cuts the binary event stream of Amazon Web Services into events.
//!
//! A frame has two lengths, a checksum of them, headers, a payload and a checksum of all. All numbers are big-endian.

use std::fmt;

use agent_framework_core::types::Result;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::{Buf as _, Bytes, BytesMut};
use serde_json::{Value, json};

use super::errors::unreadable;
use super::json::Fields;
use agent_framework_transport::Event;

/// The lengths and their checksum.
const PRELUDE: usize = 12;
/// The checksum at the end.
const CHECKSUM: usize = 4;
/// The service sends frames up to 16 MiB. A longer one is no frame.
const LONGEST: usize = 24 * 1024 * 1024;

/// Reads frames from parts of a body.
#[derive(Default)]
pub(super) struct FrameReader(BytesMut);

impl FrameReader {
    /// Reads the next part of the body and adds each event that is complete now.
    pub(super) fn read(&mut self, part: &[u8], events: &mut Vec<Event>) -> Result<()> {
        self.0.extend_from_slice(part);
        while let Some(frame) = self.next_frame()? {
            events.extend(event(frame)?);
        }
        Ok(())
    }

    /// True when the body ended inside of a frame.
    pub(super) fn is_cut(&self) -> bool {
        !self.0.is_empty()
    }

    fn next_frame(&mut self) -> Result<Option<Frame>> {
        let Some(mut prelude) = self.0.get(..PRELUDE) else {
            return Ok(None);
        };
        let sum = crc(prelude.get(..8).unwrap_or_default());
        let (all, headers) = (length(prelude.get_u32()), length(prelude.get_u32()));
        let is_right = prelude.get_u32() == sum;
        let payload = all
            .checked_sub(PRELUDE + CHECKSUM)
            .and_then(|rest| rest.checked_sub(headers));
        let Some(payload) = payload.filter(|_| is_right && all <= LONGEST) else {
            return Err(broken("its lengths are wrong"));
        };
        if self.0.len() < all {
            return Ok(None);
        }
        let mut frame = self.0.split_to(all).freeze();
        let sum = crc(frame.get(..all - CHECKSUM).unwrap_or_default());
        frame.advance(PRELUDE);
        let headers = frame.split_to(headers);
        let payload = frame.split_to(payload);
        if frame.get_u32() != sum {
            return Err(broken("its checksum is wrong"));
        }
        Ok(Some(Frame { headers, payload }))
    }
}

struct Frame {
    headers: Bytes,
    payload: Bytes,
}

/// An event of the model is in base64 inside of JSON. An exception becomes an error in the form of the Messages API.
fn event(frame: Frame) -> Result<Option<Event>> {
    let headers = texts(frame.headers).ok_or_else(|| broken("its headers are wrong"))?;
    let header = |name: &str| {
        let mut all = headers.iter();
        all.find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    let kind = header(":message-type").unwrap_or("event");
    if kind != "event" {
        let code = header(":exception-type").or_else(|| header(":error-code"));
        let body: Value = serde_json::from_slice(&frame.payload).unwrap_or_default();
        let text = body.text("message").or_else(|| header(":error-message"));
        let error = json!({"type": code.unwrap_or(kind), "message": text.unwrap_or_default()});
        let event = json!({"type": "error", "error": error});
        return Ok(Some(Event {
            name: "error".to_owned(),
            data: event.to_string().into(),
        }));
    }
    if header(":event-type").is_some_and(|name| name != "chunk") {
        return Ok(None);
    }
    let body: Value = serde_json::from_slice(&frame.payload).map_err(unreadable)?;
    let Some(text) = body.text("bytes") else {
        return Ok(None);
    };
    let data = STANDARD.decode(text).map_err(unreadable)?;
    Ok(Some(Event {
        name: String::new(),
        data: data.into(),
    }))
}

/// The headers that are texts. `None`: a header does not end where it must.
fn texts(mut rest: Bytes) -> Option<Vec<(String, String)>> {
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
            6 | 7 => usize::from(take(&mut rest, 2)?.get_u16()),
            9 => 16,
            _ => return None,
        };
        let value = take(&mut rest, count)?;
        if kind == 7 {
            found.push((text(&name), text(&value)));
        }
    }
    Some(found)
}

fn length(number: u32) -> usize {
    usize::try_from(number).unwrap_or(usize::MAX)
}

/// CRC-32 as in zip files.
pub(super) fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            let mask = (sum & 1).wrapping_neg();
            (sum >> 1) ^ (0xEDB8_8320 & mask)
        })
    })
}

fn broken(why: &'static str) -> agent_framework_core::types::Error {
    unreadable(BrokenFrame(why))
}

#[derive(Debug)]
struct BrokenFrame(&'static str);

impl fmt::Display for BrokenFrame {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a frame of the event stream is broken: {}", self.0)
    }
}

impl std::error::Error for BrokenFrame {}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(headers: &[(&str, &str)], payload: &[u8]) -> Vec<u8> {
        let mut head = Vec::new();
        for (name, value) in headers {
            head.push(u8::try_from(name.len()).unwrap());
            head.extend_from_slice(name.as_bytes());
            head.push(7);
            head.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
            head.extend_from_slice(value.as_bytes());
        }
        let all = PRELUDE + head.len() + payload.len() + CHECKSUM;
        let mut out = Vec::new();
        out.extend_from_slice(&u32::try_from(all).unwrap().to_be_bytes());
        out.extend_from_slice(&u32::try_from(head.len()).unwrap().to_be_bytes());
        out.extend_from_slice(&crc(&out).to_be_bytes());
        out.extend_from_slice(&head);
        out.extend_from_slice(payload);
        out.extend_from_slice(&crc(&out).to_be_bytes());
        out
    }

    fn chunk(event: &str) -> Vec<u8> {
        let payload = json!({"bytes": STANDARD.encode(event), "p": "abc"}).to_string();
        let headers = [(":event-type", "chunk"), (":message-type", "event")];
        frame(&headers, payload.as_bytes())
    }

    #[test]
    fn the_checksum_is_the_known_one() {
        assert_eq!(crc(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn events_are_the_same_for_each_cut_of_the_body() {
        let mut body = chunk(r#"{"type":"ping"}"#);
        body.extend(chunk(r#"{"type":"message_stop"}"#));
        for size in 1..body.len() {
            let mut reader = FrameReader::default();
            let mut events = Vec::new();
            for part in body.chunks(size) {
                reader.read(part, &mut events).unwrap();
            }
            let texts: Vec<_> = events.iter().map(|event| event.data.as_ref()).collect();
            let expected: [&[u8]; 2] = [br#"{"type":"ping"}"#, br#"{"type":"message_stop"}"#];
            assert_eq!(texts, expected, "{size}");
            assert!(!reader.is_cut());
        }
    }

    #[test]
    fn an_exception_becomes_an_error_event() {
        let headers = [
            (":exception-type", "throttlingException"),
            (":message-type", "exception"),
        ];
        let mut events = Vec::new();
        let body = frame(&headers, br#"{"message":"slow down"}"#);
        FrameReader::default().read(&body, &mut events).unwrap();
        let event = events.first().unwrap();
        assert_eq!(event.name, "error");
        let data: Value = serde_json::from_slice(&event.data).unwrap();
        let error = json!({"type": "throttlingException", "message": "slow down"});
        assert_eq!(data, json!({"type": "error", "error": error}));
    }

    #[test]
    fn a_broken_frame_is_an_error_and_never_a_panic() {
        let good = chunk(r#"{"type":"ping"}"#);
        for place in 0..good.len() {
            let mut bad = good.clone();
            bad[place] ^= 0x55;
            let mut events = Vec::new();
            let read = FrameReader::default().read(&bad, &mut events);
            assert!(read.is_err(), "{place}");
            assert_eq!(events, []);
        }
    }
}
