//! Reads activities from the bytes of an answer.

use std::collections::VecDeque;
use std::mem::take;

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::{Activity, StreamLimits};

/// Cuts server-sent events into activities. It looks at each byte one time, and it never keeps more than one line of the limit.
/// The whole answer has limits too, because the reader of an answer keeps all of it.
///
/// As the client of Microsoft, it takes each `data:` line behind `event: activity` as one activity. Other events say nothing here.
pub(crate) struct EventReader {
    line: Vec<u8>,
    limits: StreamLimits,
    /// The bytes and the activities of this answer so far.
    bytes: usize,
    count: usize,
    /// The last `event:` line was `activity`.
    is_activity: bool,
    /// No line ended so far.
    is_first: bool,
    ready: VecDeque<Activity>,
}

impl EventReader {
    pub(crate) fn new(limits: StreamLimits) -> Self {
        Self {
            line: Vec::new(),
            limits,
            bytes: 0,
            count: 0,
            is_activity: false,
            is_first: true,
            ready: VecDeque::new(),
        }
    }

    pub(crate) fn next(&mut self) -> Option<Activity> {
        self.ready.pop_front()
    }

    /// Reads the next part of the body.
    pub(crate) fn read(&mut self, mut part: &[u8]) -> Result<()> {
        while let Some(end) = part.iter().position(|byte| matches!(byte, b'\n' | b'\r')) {
            let (line, rest) = part.split_at(end);
            self.keep(line)?;
            // An answer of empty lines must end too.
            self.count_bytes(1)?;
            self.end_line()?;
            // An empty line changes nothing, so `\r\n` may count as two line ends.
            part = rest.get(1..).unwrap_or_default();
        }
        self.keep(part)
    }

    /// The body ended. Its last line can be without a line end.
    pub(crate) fn finish(&mut self) -> Result<()> {
        self.end_line()
    }

    fn keep(&mut self, bytes: &[u8]) -> Result<()> {
        if self.line.len().saturating_add(bytes.len()) > self.limits.line {
            let limit = self.limits.line;
            return Err(too_much(&format!(
                "a line that is longer than {limit} bytes"
            )));
        }
        self.count_bytes(bytes.len())?;
        self.line.extend_from_slice(bytes);
        Ok(())
    }

    fn count_bytes(&mut self, more: usize) -> Result<()> {
        self.bytes = self.bytes.saturating_add(more);
        let limit = self.limits.answer;
        if self.bytes > limit {
            return Err(too_much(&format!(
                "an answer that is longer than {limit} bytes"
            )));
        }
        Ok(())
    }

    fn end_line(&mut self) -> Result<()> {
        let mut line = take(&mut self.line);
        // A text in UTF-8 can start with this mark.
        if take(&mut self.is_first) && line.starts_with(b"\xef\xbb\xbf") {
            line.drain(..3);
        }
        if let Some(name) = line.strip_prefix(b"event:") {
            self.is_activity = name.trim_ascii() == b"activity";
        } else if let Some(data) = line.strip_prefix(b"data:")
            && self.is_activity
        {
            let limit = self.limits.activities;
            if self.count >= limit {
                return Err(too_much(&format!(
                    "an answer with more than {limit} activities"
                )));
            }
            self.count += 1;
            self.ready.push_back(Activity::read(data)?);
        }
        // The next line uses the memory of this one again.
        line.clear();
        self.line = line;
        Ok(())
    }
}

fn too_much(what: &str) -> Error {
    let text = format!("Copilot Studio sent {what}. Set a higher limit in `StreamLimits`.");
    Error::new(ErrorKind::AgentInvalidResponse, text)
}
