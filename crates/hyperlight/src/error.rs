//! Why code gave no result.

use std::path::PathBuf;

/// An error of code in Hyperlight.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HyperlightError {
    /// The options do not fit.
    #[error("{0}")]
    Options(String),
    /// A file or folder for the code is not there.
    #[error("the host path '{}' must be an existing file or directory", .0.display())]
    NoPath(PathBuf),
    /// The files for the code cannot be used. The code did not run.
    #[error("{0}")]
    Input(String),
    /// The sandbox did not start, for example because this computer has no virtual machines. The code did not run.
    #[error("Hyperlight is not available, so the code did not run: {0}")]
    Unavailable(String),
    /// The code ran too long and was ended.
    #[error("Code execution exceeded its time limit.")]
    Timeout,
    /// The program closed the sandboxes.
    #[error("The sandboxes are closed, so the code did not run.")]
    Closed,
    /// The sandbox failed.
    #[error("{0}")]
    Failed(String),
}

impl HyperlightError {
    /// The text for the model when it gets no details. A text that can hold data of the program is left out.
    pub(crate) fn public_text(&self) -> String {
        match self {
            Self::Unavailable(_) => {
                "Hyperlight is not available, so the code did not run.".to_owned()
            }
            Self::Timeout | Self::Closed => self.to_string(),
            Self::Options(_) | Self::NoPath(_) | Self::Input(_) | Self::Failed(_) => {
                "Code execution failed.".to_owned()
            }
        }
    }
}
