//! What the Python program says.

use std::collections::BTreeMap;
use std::pin::Pin;

use serde_json::Value;
use serde_json::value::RawValue;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt};

use super::python_json::repair;
use super::{CodeActError, CodeActLimits};

/// A letter can need 12 bytes: two numbers of a half each.
const BYTES_OF_LETTER: usize = 12;
/// For the names of the fields and for a call of a tool.
const ROOM: usize = 64 * 1024;
/// How much of a wrong line an error shows.
const SHOWN_LETTERS: usize = 500;

/// The fields of a message. The values stay text, so a number keeps all its digits.
pub(super) struct Message(BTreeMap<String, Box<RawValue>>);

impl Message {
    /// Reads the next line. `None` is the end of the program.
    pub(super) async fn read(
        mut from: Pin<&mut (impl AsyncBufRead + Send)>,
        limits: &CodeActLimits,
    ) -> Result<Option<Self>, CodeActError> {
        let letters = limits.stdout.saturating_add(limits.stderr);
        let letters = letters.saturating_add(limits.result);
        let most = letters.saturating_mul(BYTES_OF_LETTER).saturating_add(ROOM);
        let mut line = Vec::new();
        let mut part = from.as_mut().take(most as u64);
        let read = part.read_until(b'\n', &mut line).await;
        read.map_err(CodeActError::io("the answer of the code cannot be read"))?;
        if line.is_empty() {
            return Ok(None);
        }
        if line.len() >= most {
            return Err(CodeActError::TooLong(limits.result));
        }
        Self::parse(&String::from_utf8_lossy(&line)).map(Some)
    }

    fn parse(line: &str) -> Result<Self, CodeActError> {
        let fields = serde_json::from_str(&repair(line));
        fields.map(Self).map_err(|_| {
            let line: String = line.trim_end().chars().take(SHOWN_LETTERS).collect();
            CodeActError::Message(line)
        })
    }

    pub(super) fn value(&self, name: &str) -> Option<Value> {
        serde_json::from_str(self.0.get(name)?.get()).ok()
    }

    pub(super) fn text(&self, name: &str) -> Option<String> {
        match self.value(name)? {
            Value::String(text) => Some(text),
            _ => None,
        }
    }

    fn is(&self, name: &str) -> bool {
        self.value(name) == Some(Value::Bool(true))
    }

    /// The error of the code: its type, its text and the lines where it happened.
    pub(super) fn error(&self) -> CodeActError {
        let text = |name, usual: &str| self.text(name).unwrap_or_else(|| usual.to_owned());
        let kind = text("exc_type", "Error");
        let message = text("message", "Unknown subprocess error.");
        let place = text("traceback", "");
        CodeActError::Failed(if place.is_empty() {
            format!("{kind}: {message}")
        } else {
            format!("{kind}: {message}\n{place}")
        })
    }

    /// The result of the code.
    pub(super) fn result(&self, limits: &CodeActLimits) -> Result<CodeResult, CodeActError> {
        let result = match self.0.get("result") {
            Some(result) => Self::parse(result.get())?,
            None => Self(BTreeMap::new()),
        };
        let output = result.0.get("output").map(|output| output.get());
        // `None` is what most calls give, for example `print`. It says nothing.
        let output = output.filter(|output| *output != "null" && result.is("output_present"));
        if output.is_some_and(|output| output.len() > limits.result) {
            return Err(CodeActError::TooLong(limits.result));
        }
        // Python counts letters and not bytes.
        let cut = |name: &str, limit: usize| {
            let mut text = result.text(name).unwrap_or_default();
            let is_cut = text.len() > limit;
            text.truncate(text.floor_char_boundary(limit));
            (text, is_cut)
        };
        let (stdout, stdout_cut) = cut("stdout", limits.stdout);
        let (stderr, stderr_cut) = cut("stderr", limits.stderr);
        Ok(CodeResult {
            stdout,
            stderr,
            stdout_truncated: stdout_cut || result.is("stdout_truncated"),
            stderr_truncated: stderr_cut || result.is("stderr_truncated"),
            output: output.map(str::to_owned),
        })
    }
}

/// What the code wrote and gave back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodeResult {
    /// The normal output.
    pub stdout: String,
    /// The error output.
    pub stderr: String,
    /// Whether the end of the normal output is missing.
    pub stdout_truncated: bool,
    /// Whether the end of the error output is missing.
    pub stderr_truncated: bool,
    /// The value of the last line as JSON, when the last line is an expression.
    pub output: Option<String>,
}
