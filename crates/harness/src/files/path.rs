//! Relative paths with `/`.

use super::error::{FileError, FileResult};

/// The most parts of a path.
const MOST_PARTS: usize = 255;
/// The most letters of a path.
const MOST_LETTERS: usize = 4096;

/// The clean form of the path of a file: parts with one `/` between them.
///
/// `\` is the same as `/`. Spaces at the ends stay: ` a.txt` and `a.txt` are two files. The path is one that a model wrote. For an id, for example of a session,
/// use [`safe_name`](agent_framework_agent::files::safe_name): here `a` and `a//` would be one name.
///
/// # Errors
///
/// The path is empty, too long, ends with a separator, starts at a root, or has a part `.` or `..`.
pub fn normal_file(path: &str) -> Result<String, FileError> {
    if path.trim().is_empty() {
        return Err(FileError::refused(
            "A file path must not be empty or whitespace-only.",
        ));
    }
    if path.ends_with(['/', '\\']) {
        return Err(invalid(
            path,
            "A file path must not end with a path separator.",
        ));
    }
    normal(path)
}

/// The clean form of the path of a directory. An empty path, or one with only spaces, is the root of the store.
///
/// # Errors
///
/// The path is too long, starts at a root, or has a part `.` or `..`.
pub fn normal_directory(path: &str) -> Result<String, FileError> {
    if path.trim().is_empty() {
        return Ok(String::new());
    }
    normal(path)
}

fn normal(path: &str) -> FileResult<String> {
    let mut start = path.chars();
    let is_drive = start.next().is_some_and(char::is_alphabetic) && start.next() == Some(':');
    if is_drive || path.starts_with(['/', '\\']) {
        let rule = "Paths must be relative and must not start with '/', '\\', or a drive root.";
        return Err(invalid(path, rule));
    }
    let mut result = String::with_capacity(path.len());
    let mut count = 0;
    for part in path.split(['/', '\\']).filter(|part| !part.is_empty()) {
        if matches!(part, "." | "..") {
            return Err(invalid(
                path,
                "Paths must not contain '.' or '..' segments.",
            ));
        }
        if count > 0 {
            result.push('/');
        }
        result.push_str(part);
        count += 1;
    }
    if count > MOST_PARTS || result.chars().nth(MOST_LETTERS).is_some() {
        return Err(FileError::too_long());
    }
    Ok(result)
}

/// True when this path leads to the name that it shows. A name on a disk can have a `\`, for example, and then the path of it is the
/// path of another file. So a store does not show such a name, and a search does not read it.
pub(super) fn is_exact(path: &str) -> bool {
    !path.trim().is_empty() && normal(path).is_ok_and(|normal| normal == path)
}

fn invalid(path: &str, rule: &str) -> FileError {
    FileError::Refused(format!("Invalid path: '{path}'. {rule}"))
}

/// Puts two clean paths together. Each one can be empty.
pub(crate) fn join(directory: &str, path: &str) -> String {
    match (directory, path) {
        ("", path) => path.to_owned(),
        (directory, "") => directory.to_owned(),
        (directory, path) => format!("{directory}/{path}"),
    }
}

/// The directory of a clean path, and the name in it.
pub(super) fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}
