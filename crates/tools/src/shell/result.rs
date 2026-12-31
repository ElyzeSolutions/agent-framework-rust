//! What a command gave back.

use std::time::Duration;

use agent_framework_core::types::{Content, JsonMap};
use serde_json::Value;

/// The result of one command.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ShellResult {
    /// The normal output. Its middle is missing when it was too long.
    pub stdout: String,
    /// The error output. Its middle is missing when it was too long.
    pub stderr: String,
    /// The exit code of the command. It is 124 when a session ended the command after its time.
    pub exit_code: i32,
    /// How long the command ran.
    pub duration: Duration,
    /// Whether one of the outputs was too long.
    pub truncated: bool,
    /// Whether the command was ended after its time.
    pub timed_out: bool,
}

impl ShellResult {
    /// A command that ended. It took no time, and nothing is cut: set the other fields when you know more.
    #[must_use]
    pub fn new(stdout: impl Into<String>, stderr: impl Into<String>, exit_code: i32) -> Self {
        Self {
            stdout: stdout.into(),
            stderr: stderr.into(),
            exit_code,
            duration: Duration::ZERO,
            truncated: false,
            timed_out: false,
        }
    }

    /// The result as one text for the model.
    #[must_use]
    pub fn format_for_model(&self) -> String {
        let mut parts = Vec::new();
        if !self.stdout.is_empty() {
            parts.push(self.stdout.clone());
        }
        if !self.stderr.is_empty() {
            parts.push(format!("stderr: {}", self.stderr));
        }
        if self.truncated {
            parts.push("[output truncated]".to_owned());
        }
        if self.timed_out {
            parts.push("[command timed out]".to_owned());
        }
        parts.push(format!("exit_code: {}", self.exit_code));
        parts.join("\n")
    }

    /// The text for the model. The single fields are in its additional properties, for the program and for a client that has a shell of
    /// its own.
    #[must_use]
    pub fn into_content(self) -> Content {
        let mut content = Content::text(self.format_for_model());
        content.additional_properties = JsonMap::from_iter([
            ("stdout".to_owned(), Value::from(self.stdout)),
            ("stderr".to_owned(), Value::from(self.stderr)),
            ("exit_code".to_owned(), Value::from(self.exit_code)),
            ("truncated".to_owned(), Value::from(self.truncated)),
            ("timed_out".to_owned(), Value::from(self.timed_out)),
        ]);
        content
    }
}
