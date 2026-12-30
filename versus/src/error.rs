//! The error of this crate.

use std::path::PathBuf;

/// A failure of the comparison itself. A failure inside a scenario is a part of its [`Outcome`](crate::Outcome).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file cannot be read or written.
    #[error("{path}: {source}")]
    File {
        /// The file.
        path: PathBuf,
        /// The reason.
        source: std::io::Error,
    },
    /// A file does not have the expected format.
    #[error("{path}: {source}")]
    Format {
        /// The file.
        path: PathBuf,
        /// The reason.
        source: serde_json::Error,
    },
    /// A scenario asks for something that cannot work.
    #[error("scenario {name}: {reason}")]
    Scenario {
        /// The name of the scenario.
        name: String,
        /// The reason.
        reason: String,
    },
    /// The model server cannot start.
    #[error("the model server cannot start: {0}")]
    Server(#[source] std::io::Error),
    /// The program under test does not follow the protocol, or it stopped.
    #[error("the runner {program}: {reason}")]
    Runner {
        /// The program.
        program: String,
        /// The reason.
        reason: String,
    },
    /// The command line is wrong.
    #[error("{0}")]
    Usage(String),
}
