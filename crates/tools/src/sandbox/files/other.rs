//! Opens a file by its path. The standard library cannot open a name from an open folder here, so the path is checked before and after.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
use std::path::Path;

use super::is_link;

pub(super) fn open(root: &Path, parts: &[&OsStr]) -> io::Result<File> {
    let path = check(root, parts)?;
    let file = File::open(&path)?;
    check(root, parts)?;
    Ok(file)
}

/// The path, when no part of it is a link.
fn check(root: &Path, parts: &[&OsStr]) -> io::Result<std::path::PathBuf> {
    let mut path = root.to_owned();
    for part in std::iter::once(None).chain(parts.iter().map(Some)) {
        if let Some(part) = part {
            path.push(part);
        }
        if is_link(&path.symlink_metadata()?) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(path)
}

/// Whether both are most probably one file. A number for each file has no stable function in the standard library.
pub(super) fn is_same(one: &Metadata, other: &Metadata) -> bool {
    one.created().ok() == other.created().ok()
}
