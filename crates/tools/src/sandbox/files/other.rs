//! Opens a file by its path. The standard library cannot open a name from an open folder here.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use super::is_link;

/// Each part of the path stays open until the file is open, without the right for others to rename or delete it. So nobody can put a link
/// in its place meanwhile.
#[cfg(windows)]
pub(super) fn open(root: &Path, parts: &[&OsStr]) -> io::Result<File> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    const SHARE_READ_WRITE: u32 = 0x3;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    /// Windows opens a folder only with it.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;

    let mut held = Vec::with_capacity(parts.len() + 1);
    for path in steps(root, parts) {
        let part = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
            .open(path)?;
        refuse_link(&part.metadata()?)?;
        held.push(part);
    }
    // An empty folder can become a junction while it is open.
    for part in &held {
        refuse_link(&part.metadata()?)?;
    }
    held.pop().ok_or_else(|| io::ErrorKind::NotFound.into())
}

/// The standard library cannot hold a folder here, so the path is checked before and after.
#[cfg(not(windows))]
pub(super) fn open(root: &Path, parts: &[&OsStr]) -> io::Result<File> {
    let check = || steps(root, parts).try_for_each(|path| refuse_link(&path.symlink_metadata()?));
    check()?;
    let file = File::open(root.join(parts.iter().collect::<PathBuf>()))?;
    check()?;
    Ok(file)
}

/// The root, each folder on the way, and the file.
fn steps(root: &Path, parts: &[&OsStr]) -> impl Iterator<Item = PathBuf> {
    let more = parts.iter().scan(root.to_owned(), |path, part| {
        path.push(part);
        Some(path.clone())
    });
    std::iter::once(root.to_owned()).chain(more)
}

fn refuse_link(metadata: &Metadata) -> io::Result<()> {
    if is_link(metadata) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

/// Whether both are most probably one file. A number for each file has no stable function in the standard library.
pub(super) fn is_same(one: &Metadata, other: &Metadata) -> bool {
    one.created().ok() == other.created().ok()
}
