//! Separates the output of a command from the line that marks its end.

use std::time::{Duration, Instant};

use crate::shell::ShellError;
use crate::shell::buffer::{OutputLimits, TextBuffer};

/// An exit code fits into this many bytes. Never keep more while the end of its line is missing.
const LONGEST_STATUS: usize = 32;
/// How long the exit code can come after its marker.
const STATUS_TIME: Duration = Duration::from_secs(1);

/// The outputs of one command of a session, while they come in.
#[derive(Debug)]
pub struct CommandOutput {
    marker: Vec<u8>,
    stdout: TextBuffer,
    stderr: TextBuffer,
    stdout_bytes: u64,
    exit_code: Option<i32>,
    marker_seen: Option<Instant>,
    pending: Vec<u8>,
}

impl CommandOutput {
    /// The marker is the text that the shell writes after the command. Then `_` and the exit code follow.
    #[must_use]
    pub fn new(marker: &str, limits: OutputLimits) -> Self {
        Self {
            marker: marker.as_bytes().to_vec(),
            stdout: TextBuffer::new(limits.stdout).without_last_line_ends(),
            stderr: TextBuffer::new(limits.stderr),
            stdout_bytes: 0,
            exit_code: None,
            marker_seen: None,
            pending: Vec::new(),
        }
    }

    /// Takes bytes of the normal output. A marker can come in several pieces.
    ///
    /// # Errors
    ///
    /// The text after the marker is too long for an exit code.
    pub fn read_stdout(&mut self, bytes: &[u8]) -> Result<(), ShellError> {
        if self.exit_code.is_some() {
            return Ok(());
        }
        self.pending.extend_from_slice(bytes);
        if self.marker_seen.is_none() {
            let Some(start) = find(&self.pending, &self.marker) else {
                self.pass_on(self.pending.len() - self.start_of_marker());
                return Ok(());
            };
            self.pass_on(start);
            self.stdout.finish();
            self.pending.drain(..self.marker.len());
            self.marker_seen = Some(Instant::now());
        }
        let line_end = self.pending.iter().position(|byte| *byte == b'\n');
        if line_end.unwrap_or(self.pending.len()) > LONGEST_STATUS {
            let text = "shell completion marker has an oversized exit status";
            return Err(ShellError::Session(text.to_owned()));
        }
        if let Some(line_end) = line_end {
            self.pending.truncate(line_end);
            self.take_exit_code();
        }
        Ok(())
    }

    /// Takes bytes of the error output.
    pub fn read_stderr(&mut self, bytes: &[u8]) {
        self.stderr.append(bytes);
    }

    /// Says that nothing more comes.
    pub fn finish(&mut self) {
        self.stderr.finish();
        if self.exit_code.is_some() {
            return;
        }
        if self.marker_seen.is_some() {
            self.take_exit_code();
        } else {
            self.pass_on(self.pending.len());
            self.stdout.finish();
        }
    }

    /// The exit code, as soon as its line is complete. It is -1 when the shell wrote no number.
    #[must_use]
    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    /// How many bytes the command wrote. A possible start of the marker does not count.
    #[must_use]
    pub fn stdout_bytes(&self) -> u64 {
        self.stdout_bytes
    }

    /// The number of bytes that are not in an output, because they can belong to the marker or to the exit code.
    #[must_use]
    pub fn pending_bytes(&self) -> usize {
        self.pending.len()
    }

    /// The normal output without the line ends at its end.
    #[must_use]
    pub fn stdout(&self) -> &TextBuffer {
        &self.stdout
    }

    /// The error output.
    #[must_use]
    pub fn stderr(&self) -> &TextBuffer {
        &self.stderr
    }

    /// When the exit code must be there, once the marker is.
    pub(super) fn status_until(&self) -> Option<Instant> {
        self.marker_seen.map(|seen| seen + STATUS_TIME)
    }

    fn take_exit_code(&mut self) {
        self.exit_code = Some(parse_status(&self.pending));
        self.pending.clear();
    }

    /// Gives the first waiting bytes to the output.
    fn pass_on(&mut self, length: usize) {
        let bytes: Vec<u8> = self.pending.drain(..length).collect();
        self.stdout_bytes = self.stdout_bytes.saturating_add(bytes.len() as u64);
        self.stdout.append(&bytes);
    }

    /// The length of the longest start of the marker at the end of the waiting bytes.
    fn start_of_marker(&self) -> usize {
        let longest = self.marker.len().saturating_sub(1).min(self.pending.len());
        let mut lengths = (0..=longest).rev();
        let is_start = |length: &usize| {
            let start = self.marker.get(..*length).unwrap_or_default();
            self.pending.ends_with(start)
        };
        lengths.find(is_start).unwrap_or_default()
    }
}

fn find(text: &[u8], part: &[u8]) -> Option<usize> {
    if part.is_empty() {
        return Some(0);
    }
    text.windows(part.len()).position(|window| window == part)
}

/// Reads the number of `_<number>` after the marker. Without a number it is -1.
#[must_use]
pub fn parse_status(text: &[u8]) -> i32 {
    let Some(text) = text.strip_prefix(b"_") else {
        return -1;
    };
    let is_digit = |byte: &&u8| byte.is_ascii_digit() || **byte == b'-';
    let digits = text.iter().take_while(is_digit).count();
    let digits = text
        .get(..digits)
        .and_then(|text| std::str::from_utf8(text).ok());
    digits.and_then(|digits| digits.parse().ok()).unwrap_or(-1)
}
