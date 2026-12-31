//! Why code gave no result.

use std::path::PathBuf;
use std::time::Duration;

/// An error of code in Monty.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MontyError {
    /// The options do not fit.
    #[error("{0}")]
    Options(String),
    /// A mount needs a folder.
    #[error("the host path '{}' of a mount must be an existing directory", .0.display())]
    NoDirectory(PathBuf),
    /// The interpreter did not start. The code did not run.
    #[error("Monty is not available, so the code did not run: {0}")]
    Unavailable(String),
    /// The check of the types refused the code. The code did not run.
    #[error("{0}")]
    Typing(String),
    /// The code ended with a Python exception. The text has its type and its message.
    #[error("{0}")]
    Raised(String),
    /// The code ran too long and was ended.
    #[error("The code ran longer than {} seconds.", .0.as_secs_f64())]
    Timeout(Duration),
    /// Another call has the writable mount for too long.
    #[error("Timed out after {} seconds waiting for another execute_code call that uses the same writable mount.", .0.as_secs_f64())]
    Busy(Duration),
    /// The code asked for something that nobody can answer.
    #[error("{0}")]
    Unsupported(String),
    /// The interpreter failed.
    #[error("{0}")]
    Runtime(String),
}

impl MontyError {
    /// The text for the model when it gets no details. A text that can hold data of the program is left out.
    pub(crate) fn public_text(&self) -> Option<String> {
        match self {
            Self::Unavailable(_) => {
                Some("Monty is not available, so the code did not run.".to_owned())
            }
            // These texts have only the code, the names of the tools and limits.
            Self::Typing(_) | Self::Timeout(_) | Self::Busy(_) | Self::Unsupported(_) => {
                Some(self.to_string())
            }
            Self::Options(_) | Self::NoDirectory(_) | Self::Raised(_) | Self::Runtime(_) => None,
        }
    }
}
