//! Reads activities from the bytes of an answer.

use std::collections::VecDeque;
use std::mem::take;

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::Activity;

/// Cuts server-sent events into activities. It looks at each byte one time, and it never keeps more than one line of the limit.
///
/// As the client of Microsoft, it takes each `data:` line behind `event: activity` as one activity. Other events say nothing here.
pub(crate) struct EventReader {
    line: Vec<u8>,
    limit: usize,
    /// The last `event:` line was `activity`.
    is_activity: bool,
    ready: VecDeque<Activity>,
}

impl EventReader {
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            line: Vec::new(),
            limit,
            is_activity: false,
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
        if self.line.len().saturating_add(bytes.len()) > self.limit {
            let text = format!(
                "Copilot Studio sent a line that is longer than {} bytes. Set a higher limit in `StreamLimits`.",
                self.limit
            );
            return Err(Error::new(ErrorKind::AgentInvalidResponse, text));
        }
        self.line.extend_from_slice(bytes);
        Ok(())
    }

    fn end_line(&mut self) -> Result<()> {
        let mut line = take(&mut self.line);
        if let Some(name) = line.strip_prefix(b"event:") {
            self.is_activity = name.trim_ascii() == b"activity";
        } else if let Some(data) = line.strip_prefix(b"data:")
            && self.is_activity
        {
            self.ready.push_back(Activity::read(data)?);
        }
        // The next line uses the memory of this one again.
        line.clear();
        self.line = line;
        Ok(())
    }
}
