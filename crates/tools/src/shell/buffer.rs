//! Keeps the beginning and the end of a long output.

use std::collections::VecDeque;

use super::ShellError;

/// Keeps the first and the last bytes of a stream, and counts the ones between them. It never needs more memory than its limit.
#[derive(Debug, Clone)]
pub struct OutputBuffer {
    limit: usize,
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: u64,
}

impl OutputBuffer {
    /// A buffer that keeps this number of bytes. With an odd number the end gets the additional byte.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            head: Vec::new(),
            tail: VecDeque::new(),
            total: 0,
        }
    }

    /// The number of bytes that came in.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The number of bytes that are kept.
    #[must_use]
    pub fn kept(&self) -> usize {
        self.head.len() + self.tail.len()
    }

    /// Adds bytes at the end.
    pub fn append(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        let room = (self.limit / 2).saturating_sub(self.head.len());
        let (head, rest) = bytes.split_at(room.min(bytes.len()));
        self.head.extend_from_slice(head);

        let limit = self.limit - self.limit / 2;
        let rest = rest.get(rest.len().saturating_sub(limit)..);
        let rest = rest.unwrap_or_default();
        let excess = (self.tail.len() + rest.len()).saturating_sub(limit);
        self.tail.drain(..excess);
        self.tail.extend(rest);
    }

    /// Adds what another buffer with the same limit kept. Its gap stays a gap.
    pub fn append_buffer(&mut self, other: &Self) {
        self.append(&other.head);
        let gap = other.total.saturating_sub(other.kept() as u64);
        self.total = self.total.saturating_add(gap);
        let (one, two) = other.tail.as_slices();
        self.append(one);
        self.append(two);
    }

    /// The text, and whether its middle is missing. Bytes that are no UTF-8 become `U+FFFD`, but a letter that only the cut made
    /// incomplete goes away.
    #[must_use]
    pub fn format(&self) -> (String, bool) {
        let (one, two) = self.tail.as_slices();
        let mut tail = [one, two].concat();
        if self.total <= self.limit as u64 {
            let mut all = self.head.clone();
            all.append(&mut tail);
            return (String::from_utf8_lossy(&all).into_owned(), false);
        }
        let head = String::from_utf8_lossy(without_cut_end(&self.head));
        let tail = String::from_utf8_lossy(without_cut_start(&tail));
        // What was over the limit. The few bytes of a letter that the cut made incomplete are not in it, as in Python.
        let gap = self.total - self.limit as u64;
        let text = format!("{head}\n[... truncated {gap} bytes ...]\n{tail}");
        (text, true)
    }
}

/// Without a letter at the end that has only its first bytes.
fn without_cut_end(bytes: &[u8]) -> &[u8] {
    let start = bytes.iter().rposition(|byte| byte & 0xC0 != 0x80);
    let Some((before, last)) = start.and_then(|start| bytes.split_at_checked(start)) else {
        return bytes;
    };
    let cut = std::str::from_utf8(last).is_err_and(|error| error.error_len().is_none());
    if cut { before } else { bytes }
}

/// Without the last bytes of a letter at the start. A letter has at most three of them.
fn without_cut_start(bytes: &[u8]) -> &[u8] {
    let rest = bytes
        .iter()
        .take(3)
        .take_while(|byte| **byte & 0xC0 == 0x80);
    bytes.get(rest.count()..).unwrap_or(bytes)
}

/// Decodes a stream while it comes in, and keeps the first and the last bytes of its text.
#[derive(Debug, Clone)]
pub struct TextBuffer {
    limit: usize,
    text: OutputBuffer,
    /// Line ends that are not in `text`, because they can be the last ones. `None` when they stay.
    line_ends: Option<OutputBuffer>,
    /// The first bytes of a letter whose other bytes did not come yet.
    open: Vec<u8>,
}

impl TextBuffer {
    /// A buffer that keeps this number of bytes.
    #[must_use]
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            text: OutputBuffer::new(limit),
            line_ends: None,
            open: Vec::new(),
        }
    }

    /// Leaves out all line ends at the end of the stream. Also a million of them need no more memory than the limit.
    #[must_use]
    pub fn without_last_line_ends(mut self) -> Self {
        self.line_ends = Some(OutputBuffer::new(self.limit));
        self
    }

    /// The largest number of bytes that one part of the buffer keeps.
    #[must_use]
    pub fn kept(&self) -> usize {
        let line_ends = self.line_ends.as_ref().map_or(0, OutputBuffer::kept);
        self.text.kept().max(line_ends)
    }

    /// Adds bytes at the end. A letter can come in several pieces.
    pub fn append(&mut self, bytes: &[u8]) {
        let mut open = std::mem::take(&mut self.open);
        open.extend_from_slice(bytes);
        let mut rest = open.as_slice();
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    self.push(text);
                    return;
                }
                Err(error) => {
                    let (valid, other) = rest.split_at(error.valid_up_to());
                    self.push(std::str::from_utf8(valid).unwrap_or_default());
                    let Some(wrong) = error.error_len() else {
                        self.open = other.to_vec();
                        return;
                    };
                    self.push("\u{FFFD}");
                    rest = other.get(wrong..).unwrap_or_default();
                }
            }
        }
    }

    /// Says that the stream ended. An incomplete letter becomes `U+FFFD`.
    pub fn finish(&mut self) {
        if !std::mem::take(&mut self.open).is_empty() {
            self.push("\u{FFFD}");
        }
    }

    /// The text, and whether its middle is missing.
    #[must_use]
    pub fn format(&self) -> (String, bool) {
        self.text.format()
    }

    fn push(&mut self, text: &str) {
        let Some(line_ends) = &mut self.line_ends else {
            self.text.append(text.as_bytes());
            return;
        };
        let (text, ends) = text.split_at(text.trim_end_matches(['\r', '\n']).len());
        if !text.is_empty() {
            self.text.append_buffer(line_ends);
            *line_ends = OutputBuffer::new(self.limit);
            self.text.append(text.as_bytes());
        }
        line_ends.append(ends.as_bytes());
    }
}

/// Keeps the first and the last bytes of a text, `limit` together. The second value says whether something is missing.
///
/// # Errors
///
/// The limit is 0. It would not mean "no limit".
pub fn truncate_head_tail(bytes: &[u8], limit: usize) -> Result<(String, bool), ShellError> {
    check_limit(limit, "cap")?;
    let mut buffer = OutputBuffer::new(limit);
    buffer.append(bytes);
    Ok(buffer.format())
}

pub(crate) fn check_limit(limit: usize, name: &str) -> Result<(), ShellError> {
    if limit == 0 {
        let text = format!("{name} must be positive; got {limit}");
        return Err(ShellError::Options(text));
    }
    Ok(())
}

/// How many bytes of each output of a command are kept. The two outputs do not share their limits.
///
/// The text can be a little longer: it says how much is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimits {
    /// For the normal output.
    pub stdout: usize,
    /// For the error output.
    pub stderr: usize,
}

impl Default for OutputLimits {
    /// 64 KiB for each.
    fn default() -> Self {
        Self {
            stdout: 64 * 1024,
            stderr: 64 * 1024,
        }
    }
}

impl OutputLimits {
    pub(crate) fn check(self) -> Result<Self, ShellError> {
        check_limit(self.stdout, "max_stdout_bytes")?;
        check_limit(self.stderr, "max_stderr_bytes")?;
        Ok(self)
    }
}
