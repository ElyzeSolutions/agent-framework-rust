//! Checks Python code before it runs.

use std::path::{Path, PathBuf};
use std::pin::pin;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;

use super::python::Script;
use super::{CodeActError, ValidationOptions};
use crate::process::Process;
use crate::shell::OutputLimits;
use crate::shell::parts::{CaptureOptions, capture};

/// Enough for the errors of a very long code.
const OUTPUT: usize = 1024 * 1024;

/// Reads code with Python's own parser and refuses what its lists do not allow. It never runs the code.
///
/// The check finds the usual ways to dangerous functions. It is no sandbox.
#[derive(Debug, Clone)]
pub struct CodeValidator {
    python: PathBuf,
    script: Script,
    timeout: Duration,
    options: ValidationOptions,
}

impl CodeValidator {
    /// A check with this Python program and this time for each code.
    #[must_use]
    pub fn new(python: impl Into<PathBuf>, timeout: Duration, options: ValidationOptions) -> Self {
        let script = options.script.clone();
        Self {
            python: python.into(),
            script: script.map_or(Script::VALIDATOR, Script::File),
            timeout,
            options,
        }
    }

    /// The Python program.
    #[must_use]
    pub fn python(&self) -> &Path {
        &self.python
    }

    /// Checks code.
    ///
    /// # Errors
    ///
    /// [`CodeActError::Rejected`] when the code is not allowed, or when the check takes too long. Another error when Python does not start.
    pub async fn validate(&self, code: &str) -> Result<(), CodeActError> {
        let command = self.script.command(&self.python);
        let start = Process::start(command);
        let (process, pipes) = start.map_err(CodeActError::io("the check did not start"))?;
        let input = self.script.input(&self.request(code));
        let write = async {
            if let Some(mut stdin) = pipes.stdin {
                // A check that ended before it read everything says more with its answer.
                let _ = stdin.write_all(input.as_bytes()).await;
            }
            // The end of the input is the end of this block.
        };
        let options = CaptureOptions {
            timeout: Some(self.timeout),
            limits: OutputLimits {
                stdout: OUTPUT,
                stderr: OUTPUT,
            },
            ..CaptureOptions::default()
        };
        let mut read = pin!(capture(&process, pipes.stdout, pipes.stderr, options));
        let early = tokio::select! {
            captured = &mut read => Some(captured),
            () = write => None,
        };
        let captured = match early {
            Some(captured) => captured,
            None => read.await,
        };
        let captured = captured.map_err(CodeActError::io("the check cannot be read"))?;
        if captured.timed_out {
            let seconds = self.timeout.as_secs_f64();
            let text = format!("Code validation exceeded {seconds} seconds.");
            return Err(CodeActError::Rejected(text));
        }
        // It ended, and it starts nothing.
        process.release();
        if process.exit_code() == Some(0) {
            return Ok(());
        }
        let (stdout, stderr) = (captured.stdout.format().0, captured.stderr.format().0);
        Err(CodeActError::Rejected(reason(stdout, stderr)))
    }

    fn request(&self, code: &str) -> Value {
        let mut request = json!({"code": code});
        let options = &self.options;
        for (name, list) in [
            ("allowed_imports", &options.allowed_imports),
            ("blocked_imports", &options.blocked_imports),
            ("allowed_builtins", &options.allowed_builtins),
            ("blocked_builtins", &options.blocked_builtins),
        ] {
            if let (Some(list), Some(request)) = (list, request.as_object_mut()) {
                request.insert(name.to_owned(), json!(list));
            }
        }
        request
    }
}

/// The text of the check about the code.
fn reason(stdout: String, stderr: String) -> String {
    if stdout.trim().is_empty() {
        return if stderr.trim().is_empty() {
            "Code validation failed.".to_owned()
        } else {
            stderr
        };
    }
    let Ok(answer) = serde_json::from_str::<Value>(&stdout) else {
        return stdout;
    };
    if let Some(errors) = answer.get("errors").and_then(Value::as_array) {
        let text = |error: &Value| {
            error
                .as_str()
                .map_or_else(|| error.to_string(), str::to_owned)
        };
        let errors: Vec<_> = errors.iter().map(text).collect();
        return if errors.is_empty() {
            stdout
        } else {
            errors.join("; ")
        };
    }
    let message = answer.get("message").and_then(Value::as_str);
    message.map(str::to_owned).unwrap_or(stdout)
}
