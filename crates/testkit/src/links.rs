//! A link that a test puts in the way.

use std::io;
use std::path::Path;

/// Makes a link to a file or to a folder.
///
/// # Errors
///
/// The system refuses it. Windows gives this right only to an administrator, or to everybody in developer mode.
#[cfg(unix)]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}

/// Makes a link to a file or to a folder. Windows has a kind of its own for each.
///
/// # Errors
///
/// The system refuses it. Windows gives this right only to an administrator, or to everybody in developer mode.
#[cfg(windows)]
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};

    if target.as_ref().is_dir() {
        symlink_dir(target, link)
    } else {
        symlink_file(target, link)
    }
}
