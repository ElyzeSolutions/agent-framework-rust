//! Files of this computer that the code can read.

use std::path::{Path, PathBuf};

use super::HyperlightError;

/// Where the code finds its files.
pub const INPUT_PATH: &str = "/input";
/// Where the code writes its results.
pub const OUTPUT_PATH: &str = "/output";

/// A file or a folder of this computer that the code can read below `/input`. The code gets a copy, so it can never change the real files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMount {
    host_path: PathBuf,
    /// Below `/input`.
    place: String,
}

impl FileMount {
    /// Shows a file or a folder to the code under a path like `/input/data` or `data`.
    ///
    /// # Errors
    ///
    /// The host path does not exist, or the path for the code is not below `/input`.
    pub fn new(host_path: impl AsRef<Path>, mount_path: &str) -> Result<Self, HyperlightError> {
        Ok(Self {
            place: normalize_mount_path(mount_path)?,
            host_path: real_path(host_path.as_ref())?,
        })
    }

    /// The real path on this computer.
    #[must_use]
    pub fn host_path(&self) -> &Path {
        &self.host_path
    }

    /// The path for the code. It starts with `/input/`.
    #[must_use]
    pub fn mount_path(&self) -> String {
        format!("{INPUT_PATH}/{}", self.place)
    }

    /// The path below `/input`.
    pub(crate) fn place(&self) -> &str {
        &self.place
    }
}

/// The path without links.
pub(crate) fn real_path(path: &Path) -> Result<PathBuf, HyperlightError> {
    path.canonicalize()
        .map_err(|_| HyperlightError::NoPath(path.to_owned()))
}

/// The path below `/input`, without `/input` itself. It is also safe on Windows, where `C:` and `.. ` mean something.
///
/// # Errors
///
/// The path is empty, or it is not below `/input`.
pub fn normalize_mount_path(mount_path: &str) -> Result<String, HyperlightError> {
    let wrong = |text: &str| Err(HyperlightError::Options(text.to_owned()));
    let outside = "mount_path must be a relative path under /input.";
    let path = mount_path.trim().replace('\\', "/");
    if path.is_empty() {
        return wrong("mount_path must not be empty.");
    }
    if path.contains(char::is_control) {
        return wrong("mount_path must have no control characters.");
    }
    let is_input = path == INPUT_PATH || path.starts_with("/input/");
    if has_drive(&path) || (path.starts_with('/') && !is_input) {
        return wrong(outside);
    }
    let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    let mut parts: Vec<_> = parts.collect();
    if parts.first() == Some(&"input") {
        parts.remove(0);
    }
    // Windows drops spaces and dots at the end of a name, so these names mean a folder above.
    let is_dots = |part: &str| matches!(part.trim_end_matches([' ', '.']), "" | "." | "..");
    if parts.iter().any(|part| is_dots(part)) {
        return wrong("mount_path must stay within /input.");
    }
    if parts.is_empty() {
        return wrong("mount_path must point to a concrete path under /input.");
    }
    let path = parts.join("/");
    if has_drive(&path) {
        return wrong(outside);
    }
    Ok(path)
}

/// `C:` at the start of a path.
fn has_drive(path: &str) -> bool {
    let mut letters = path.chars();
    letters
        .next()
        .is_some_and(|letter| letter.is_ascii_alphabetic())
        && letters.next() == Some(':')
}
