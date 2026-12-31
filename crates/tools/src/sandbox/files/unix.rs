//! Opens a file name by name, each one from the open folder before it. So nobody can put a link in the way.

use std::ffi::OsStr;
use std::fs::{File, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use rustix::fs::{Mode, OFlags, open as open_root, openat};

/// `NONBLOCK`, because a pipe with this name would else stop the thread for ever.
const LEAF: OFlags = OFlags::RDONLY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);
const FOLDER: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

pub(super) fn open(root: &Path, parts: &[&OsStr]) -> io::Result<File> {
    let Some((name, folders)) = parts.split_last() else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let mut folder = open_root(root, FOLDER, Mode::empty())?;
    for part in folders {
        folder = openat(&folder, *part, FOLDER, Mode::empty())?;
    }
    Ok(File::from(openat(&folder, *name, LEAF, Mode::empty())?))
}

/// Whether both are one file.
pub(super) fn is_same(one: &Metadata, other: &Metadata) -> bool {
    (one.dev(), one.ino()) == (other.dev(), other.ino())
}
