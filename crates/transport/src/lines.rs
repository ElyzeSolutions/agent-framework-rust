//! Cuts the bytes of a body into lines, and lines into server-sent events.
//!
//! The network cuts a body anywhere, also inside a letter or between `\r` and `\n`. So the readers keep bytes and look at each byte one
//! time only. An image of some megabytes in one event costs no more than its length.

use std::fmt;
use std::mem::{replace, take};

use bytes::Bytes;

use crate::TransportError;

/// The most bytes of an open line or event, when nobody chose a limit. The clients take a whole body up to this length.
const LONGEST: usize = 256 * 1024 * 1024;

/// Reads lines from parts of a body. A line ends with `\n`, `\r\n` or `\r`.
pub struct LineReader {
    line: Vec<u8>,
    limit: usize,
    /// The last byte was `\r`. A `\n` after it belongs to the same line end.
    after_return: bool,
    /// The first line was read. Only before it a byte order mark can stand.
    started: bool,
}

impl Default for LineReader {
    fn default() -> Self {
        Self {
            line: Vec::new(),
            limit: LONGEST,
            after_return: false,
            started: false,
        }
    }
}

impl LineReader {
    /// Sets how many bytes a line can have. The default is 256 MiB: a service can send a line without an end.
    #[must_use]
    pub fn with_limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }

    /// Reads the next part of the body and gives each line that is complete now to `line`.
    ///
    /// # Errors
    ///
    /// A line is longer than the limit. The lines before it are out, and the reader cannot go on.
    pub fn read(
        &mut self,
        mut part: &[u8],
        mut line: impl FnMut(&[u8]),
    ) -> Result<(), TransportError> {
        if part.is_empty() {
            return Ok(());
        }
        if take(&mut self.after_return) {
            part = part.strip_prefix(b"\n").unwrap_or(part);
        }
        while let Some(end) = part.iter().position(|byte| matches!(byte, b'\n' | b'\r')) {
            let (last, rest) = part.split_at(end);
            self.add(last)?;
            self.end_line(&mut line);
            part = match rest {
                [b'\r'] => {
                    self.after_return = true;
                    &[]
                }
                [b'\r', b'\n', rest @ ..] | [_, rest @ ..] => rest,
                [] => &[],
            };
        }
        self.add(part)
    }

    fn add(&mut self, part: &[u8]) -> Result<(), TransportError> {
        if part.len() > self.limit.saturating_sub(self.line.len()) {
            return Err(TransportError::too_long(self.limit));
        }
        self.line.extend_from_slice(part);
        Ok(())
    }

    /// The body ended. Gives the last line when its line end is missing.
    pub fn finish(&mut self, line: impl FnMut(&[u8])) {
        if !self.line.is_empty() {
            self.end_line(line);
        }
    }

    fn end_line(&mut self, mut line: impl FnMut(&[u8])) {
        let mark: &[u8] = if replace(&mut self.started, true) {
            b""
        } else {
            b"\xEF\xBB\xBF"
        };
        line(self.line.strip_prefix(mark).unwrap_or(&self.line));
        // The next line uses the memory of this one again.
        self.line.clear();
    }
}

/// One server-sent event.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Event {
    /// The name of the event. It is empty when the service writes none.
    pub name: String,
    /// The lines of data, joined with a line break.
    pub data: Bytes,
}

/// The data can be the words of a person, so only their length is shown.
impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Event")
            .field("name", &self.name)
            .field("bytes", &self.data.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for LineReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LineReader")
            .field("open_bytes", &self.line.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for EventReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EventReader")
            .field("lines", &self.lines)
            .field("open_bytes", &self.open.data.len())
            .finish_non_exhaustive()
    }
}

/// Reads server-sent events from parts of a body.
#[derive(Default)]
pub struct EventReader {
    lines: LineReader,
    open: OpenEvent,
}

#[derive(Default)]
struct OpenEvent {
    name: String,
    data: Vec<u8>,
    has_data: bool,
}

impl EventReader {
    /// Sets how many bytes an event can have. The default is 256 MiB: a service can send an event without an end.
    #[must_use]
    pub fn with_limit(mut self, bytes: usize) -> Self {
        self.lines = self.lines.with_limit(bytes);
        self
    }

    /// Reads the next part of the body and adds each event that is complete now.
    ///
    /// # Errors
    ///
    /// An event is longer than the limit. The events before it are in the list, and the reader cannot go on.
    pub fn read(&mut self, part: &[u8], events: &mut Vec<Event>) -> Result<(), TransportError> {
        let limit = self.lines.limit;
        let open = &mut self.open;
        let mut fits = true;
        self.lines.read(part, |line| {
            fits = fits && line.len() <= limit.saturating_sub(open.name.len() + open.data.len());
            if fits {
                events.extend(open.line(line));
            }
        })?;
        if fits {
            Ok(())
        } else {
            Err(TransportError::too_long(limit))
        }
    }

    /// The body ended. Gives the last event when its empty line is missing. It can be cut.
    pub fn finish(&mut self) -> Option<Event> {
        let open = &mut self.open;
        // The last line has no line end, so it is not empty and ends no event.
        self.lines.finish(|line| {
            open.line(line);
        });
        open.end()
    }
}

impl OpenEvent {
    fn line(&mut self, line: &[u8]) -> Option<Event> {
        if line.is_empty() {
            return self.end();
        }
        let end = line.iter().position(|byte| *byte == b':');
        let (field, value) = line.split_at(end.unwrap_or(line.len()));
        let value = value.strip_prefix(b":").unwrap_or(value);
        let value = value.strip_prefix(b" ").unwrap_or(value);
        match field {
            b"data" => {
                if replace(&mut self.has_data, true) {
                    self.data.push(b'\n');
                }
                self.data.extend_from_slice(value);
            }
            b"event" => self.name = String::from_utf8_lossy(value).into_owned(),
            // A comment keeps the connection alive. No other field matters to a client that never connects again.
            _ => {}
        }
        None
    }

    fn end(&mut self) -> Option<Event> {
        let (name, data) = (take(&mut self.name), take(&mut self.data));
        take(&mut self.has_data).then(|| Event {
            name,
            data: data.into(),
        })
    }
}
