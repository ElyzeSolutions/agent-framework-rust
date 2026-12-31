//! The events of the Messages API inside of the binary event stream of Amazon Web Services.

use agent_framework_aws::{Frame, FrameReader};
use agent_framework_core::types::Result;
use agent_framework_transport::Event;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::errors::unreadable;
use super::json::Fields;

/// Reads the next part of the body and adds each event that is complete now.
pub(super) fn read(reader: &mut FrameReader, part: &[u8], events: &mut Vec<Event>) -> Result<()> {
    reader.push(part);
    while let Some(frame) = reader.next_frame().map_err(unreadable)? {
        events.extend(event(&frame)?);
    }
    Ok(())
}

/// An event of the model is in base64 inside of JSON. An exception becomes an error in the form of the Messages API.
fn event(frame: &Frame) -> Result<Option<Event>> {
    if let Some(failure) = frame.failure() {
        let error = json!({"type": failure.code, "message": failure.message});
        let event = json!({"type": "error", "error": error});
        return Ok(Some(Event {
            name: "error".to_owned(),
            data: event.to_string().into(),
        }));
    }
    if frame.event_type().is_some_and(|name| name != "chunk") {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(headers: &[(&str, &str)], payload: &[u8]) -> Vec<u8> {
        let frame = Frame::new(headers.iter().copied(), payload.to_vec());
        frame.to_bytes().unwrap().to_vec()
    }

    fn chunk(event: &str) -> Vec<u8> {
        let payload = json!({"bytes": STANDARD.encode(event), "p": "abc"}).to_string();
        let headers = [(":event-type", "chunk"), (":message-type", "event")];
        frame(&headers, payload.as_bytes())
    }

    #[test]
    fn events_are_the_same_for_each_cut_of_the_body() {
        let mut body = chunk(r#"{"type":"ping"}"#);
        body.extend(chunk(r#"{"type":"message_stop"}"#));
        for size in 1..body.len() {
            let mut reader = FrameReader::default();
            let mut events = Vec::new();
            for part in body.chunks(size) {
                read(&mut reader, part, &mut events).unwrap();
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
        read(&mut FrameReader::default(), &body, &mut events).unwrap();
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
            let result = read(&mut FrameReader::default(), &bad, &mut events);
            assert!(result.is_err(), "{place}");
            assert_eq!(events, []);
        }
    }
}
