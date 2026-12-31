//! Files that are named after ids of other people, and that are never half written.

pub(crate) mod json;
mod name;
mod replace;
mod work;

pub use name::{is_safe_name, safe_name};
pub use replace::{MoveFile, SystemMove, replace_file};

pub(crate) use work::exclusively;

use std::io;
use std::path::Path;

use agent_framework_core::types::{Error, ErrorKind};

/// An error of the file system. The cause stays in the error.
pub(crate) fn failed(what: &str, path: &Path, error: io::Error) -> Error {
    let text = format!("Cannot {what} '{}': {error}", path.display());
    Error::new(ErrorKind::Storage, text).with_source(error)
}
