//! Why Python code did not give a result.

use std::io;
use std::path::PathBuf;
use std::time::Duration;

/// An error of local Python code.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CodeActError {
    /// The options do not fit.
    #[error("{0}")]
    Options(String),
    /// There is no such Python program.
    #[error("there is no Python program at '{}'", .0.display())]
    MissingPython(PathBuf),
    /// There is no such folder or file for a mount.
    #[error("the host path '{}' of a mount does not exist", .0.display())]
    MissingMount(PathBuf),
    /// The check before the run does not allow the code. The code did not run.
    #[error("{0}")]
    Rejected(String),
    /// The code ran too long. It was ended with everything that it started.
    #[error("Generated code exceeded {} seconds.", .0.as_secs_f64())]
    Timeout(Duration),
    /// The code ended with a Python exception. The text has its type, its message and the lines of the code.
    #[error("{0}")]
    Failed(String),
    /// The result has more bytes than its limit.
    #[error("Generated code result exceeded the configured max of {0} bytes.")]
    TooLong(usize),
    /// The Python program ended without a result. The text is its error output.
    #[error("Local CodeAct subprocess exited without a result. stderr: {0}")]
    NoResult(String),
    /// The Python program wrote something else than a message.
    #[error("the message of the Python program cannot be read: {0}")]
    Message(String),
    /// The provider is closed.
    #[error("the provider for local code is closed")]
    Closed,
    /// The system refused something, for example the start of the program.
    #[error("{doing}: {source}")]
    Io {
        /// What was tried.
        doing: &'static str,
        /// The answer of the system.
        source: io::Error,
    },
}

impl CodeActError {
    pub(super) fn io(doing: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { doing, source }
    }
}
