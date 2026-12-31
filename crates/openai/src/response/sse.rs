//! Cuts the bytes of a body into server-sent events.
//!
//! The network cuts a body anywhere, also inside a letter or between `\r` and `\n`. So the reader keeps bytes and looks at each byte
//! one time only. An image of some megabytes in one event costs no more than its length.

use std::mem::take;

use bytes::Bytes;

/// One event.
pub(super) struct Event {
    /// The name of the event, when the service writes one.
    pub(super) name: String,
    /// The lines of data, joined with a line break.
    pub(super) data: Bytes,
}

/// Reads events from parts of a body.
#[derive(Default)]
pub(super) struct EventReader {
    line: Vec<u8>,
    name: String,
    data: Vec<u8>,
    has_data: bool,
    /// The last byte was `\r`. A `\n` after it belongs to the same line end.
    after_return: bool,
    /// The first line was read. Only before it a byte order mark can stand.
    started: bool,
}

impl EventReader {
    /// Reads the next part of the body and adds each event that is complete now.
    pub(super) fn read(&mut self, mut part: &[u8], events: &mut Vec<Event>) {
        // A part without bytes says nothing about the byte after `\r`.
        if part.is_empty() {
            return;
        }
        if take(&mut self.after_return) {
            part = part.strip_prefix(b"\n").unwrap_or(part);
        }
        while let Some(end) = part.iter().position(|byte| matches!(byte, b'\n' | b'\r')) {
            let (line, rest) = part.split_at(end);
            self.line.extend_from_slice(line);
            self.end_line(events);
            part = match rest {
                [b'\r'] => {
                    self.after_return = true;
                    &[]
                }
                [b'\r', b'\n', rest @ ..] | [_, rest @ ..] => rest,
                [] => &[],
            };
        }
        if !part.is_empty() {
            self.line.extend_from_slice(part);
        }
    }

    /// The body ended. Gives the last event when its empty line is missing.
    pub(super) fn finish(&mut self) -> Option<Event> {
        let mut events = Vec::new();
        if !self.line.is_empty() {
            self.end_line(&mut events);
        }
        self.end_event(&mut events);
        events.pop()
    }

    fn end_line(&mut self, events: &mut Vec<Event>) {
        let mut line = take(&mut self.line);
        if !take_first(&mut self.started) && line.starts_with(b"\xEF\xBB\xBF") {
            line.drain(..3);
        }
        if line.is_empty() {
            self.end_event(events);
        } else {
            let end = line.iter().position(|byte| *byte == b':');
            let (field, value) = line.split_at(end.unwrap_or(line.len()));
            let value = value.strip_prefix(b":").unwrap_or(value);
            let value = value.strip_prefix(b" ").unwrap_or(value);
            match field {
                b"data" => {
                    if self.has_data {
                        self.data.push(b'\n');
                    }
                    self.has_data = true;
                    self.data.extend_from_slice(value);
                }
                b"event" => self.name = String::from_utf8_lossy(value).into_owned(),
                // A comment keeps the connection alive. No other field matters here.
                _ => {}
            }
        }
        // The next line uses the memory of this one again.
        line.clear();
        self.line = line;
    }

    fn end_event(&mut self, events: &mut Vec<Event>) {
        let (name, data) = (take(&mut self.name), take(&mut self.data));
        if take(&mut self.has_data) {
            let data = Bytes::from(data);
            events.push(Event { name, data });
        }
    }
}

/// Gives the old value and sets the mark.
fn take_first(mark: &mut bool) -> bool {
    std::mem::replace(mark, true)
}
