//! What can go wrong with a file.

use std::fmt;
use std::io;

use agent_framework_core::types::{Error, ErrorKind};

/// Why a store did not do what it should.
///
/// The text is for the model too: it never names a folder outside of the store.
#[derive(Debug)]
#[non_exhaustive]
pub enum FileError {
    /// The store refuses the input, for example a path with `..`, a link, or a file that is not text.
    Refused(String),
    /// The search pattern is not a valid regular expression.
    InvalidPattern(String),
    /// The path has a file already, and the caller did not want to replace it.
    AlreadyExists(String),
    /// The path is a directory, and the caller wants a file.
    IsDirectory(String),
    /// A part of the path before the last one is a file.
    ParentIsFile(String),
    /// The search took longer than its limit.
    TimedOut(String),
    /// The file system or another service failed.
    Io(io::Error),
}

/// A result of a store.
pub(crate) type FileResult<T> = Result<T, FileError>;

impl FileError {
    pub(crate) fn refused(text: impl Into<String>) -> Self {
        Self::Refused(text.into())
    }

    /// The error for a path that no file system would take.
    pub(crate) fn too_long() -> Self {
        let kind = io::ErrorKind::InvalidFilename;
        Self::Io(io::Error::new(kind, "File name too long"))
    }

    /// The error for a link in the path.
    pub(crate) fn link() -> Self {
        Self::refused("Invalid path: the resolved path contains a symbolic link or reparse point.")
    }
}

impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(text) | Self::InvalidPattern(text) | Self::TimedOut(text) => {
                f.write_str(text)
            }
            Self::AlreadyExists(path) => write!(f, "File already exists: '{path}'"),
            Self::IsDirectory(path) => write!(f, "Is a directory: '{path}'"),
            Self::ParentIsFile(path) => write!(f, "Not a directory: '{path}'"),
            Self::Io(error) => {
                let text = error.to_string();
                // The number of the error says nothing to a model.
                let end = text.rfind(" (os error ").unwrap_or(text.len());
                f.write_str(text.get(..end).unwrap_or(&text))
            }
        }
    }
}

impl std::error::Error for FileError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for FileError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<FileError> for Error {
    fn from(error: FileError) -> Self {
        let kind = match error {
            FileError::TimedOut(_) => ErrorKind::TimedOut,
            _ => ErrorKind::Storage,
        };
        Self::new(kind, error.to_string()).with_source(error)
    }
}
