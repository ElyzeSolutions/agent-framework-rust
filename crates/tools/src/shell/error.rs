//! Why a command did not run.

use std::io;

/// An error of a shell. A command that ran and failed is no error: see [`ShellResult::exit_code`](super::ShellResult::exit_code).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ShellError {
    /// The options of the tool do not fit.
    #[error("{0}")]
    Options(String),
    /// The shell cannot be used, for example because it has no full path.
    #[error("{0}")]
    Execution(String),
    /// The policy does not allow the command. This text goes to the model.
    #[error("Command rejected by policy: {0}")]
    Rejected(String),
    /// The backend gave up after its time. The shells of this crate give a result with `timed_out` instead.
    #[error("{0}")]
    Timeout(String),
    /// The shell that runs all the time cannot go on.
    #[error("{0}")]
    Session(String),
    /// The program for containers does not start a container.
    #[error("{0}")]
    DockerNotAvailable(String),
    /// The system refused something, for example the start of the program.
    #[error("{doing}: {source}")]
    Io {
        /// What was tried.
        doing: &'static str,
        /// The answer of the system.
        source: io::Error,
    },
}

impl ShellError {
    /// The kind of the error in one word, for a log.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Options(_) => "Options",
            Self::Execution(_) => "Execution",
            Self::Rejected(_) => "Rejected",
            Self::Timeout(_) => "Timeout",
            Self::Session(_) => "Session",
            Self::DockerNotAvailable(_) => "DockerNotAvailable",
            Self::Io { .. } => "Io",
        }
    }

    pub(crate) fn io(doing: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { doing, source }
    }
}
