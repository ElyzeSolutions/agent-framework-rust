//! Folders of Unix. Each name is opened from the folder before it, so nobody can put a link in the way between a check and its use.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use rustix::fs::{self, AtFlags, Dir, FileType, Mode, OFlags};

use super::Kind;

/// An open folder. It stays the same folder when somebody moves it or puts a link in its place.
pub(super) struct Folder(OwnedFd);

/// Only to go through a folder. Linux needs no right to read the names for that.
#[cfg(target_os = "linux")]
const THROUGH: OFlags = OFlags::PATH;
#[cfg(not(target_os = "linux"))]
const THROUGH: OFlags = OFlags::RDONLY;

const FOLDER: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);
/// `NONBLOCK`, because a pipe with this name would else stop the thread for ever.
const LEAF: OFlags = OFlags::NOFOLLOW
    .union(OFlags::NONBLOCK)
    .union(OFlags::CLOEXEC);

impl Folder {
    /// Opens the root. It must not be a link.
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        Ok(Self(fs::open(root, THROUGH | FOLDER, Mode::empty())?))
    }

    pub(super) fn child(&self, name: &str) -> io::Result<Self> {
        let child = fs::openat(&self.0, name, THROUGH | FOLDER, Mode::empty())?;
        Ok(Self(child))
    }

    pub(super) fn make_child(&self, name: &str) -> io::Result<()> {
        Ok(fs::mkdirat(&self.0, name, Mode::from_raw_mode(0o777))?)
    }

    pub(super) fn kind(&self, name: &str) -> io::Result<Kind> {
        Ok(self.kind_of(name)?)
    }

    fn kind_of<P: rustix::path::Arg>(&self, name: P) -> rustix::io::Result<Kind> {
        let stat = fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(kind(FileType::from_raw_mode(stat.st_mode)))
    }

    pub(super) fn open_to_read(&self, name: &str) -> io::Result<File> {
        let file = fs::openat(&self.0, name, OFlags::RDONLY | LEAF, Mode::empty())?;
        Ok(File::from(file))
    }

    /// Opens a file without a change of its text.
    pub(super) fn open_to_write(&self, name: &str) -> io::Result<File> {
        let file = fs::openat(&self.0, name, OFlags::WRONLY | LEAF, Mode::empty())?;
        Ok(File::from(file))
    }

    /// Makes a new file. It is an error when the name exists.
    pub(super) fn create(&self, name: &str) -> io::Result<File> {
        let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | LEAF;
        let file = fs::openat(&self.0, name, flags, Mode::from_raw_mode(0o644))?;
        Ok(File::from(file))
    }

    pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        Ok(fs::renameat(&self.0, from, &self.0, to)?)
    }

    /// Moves a file to a name that must be free. Not all file systems can do that in one step.
    pub(super) fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
        {
            use rustix::io::Errno;

            let flags = fs::RenameFlags::NOREPLACE;
            match fs::renameat_with(&self.0, from, &self.0, to, flags) {
                Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => (),
                done => return Ok(done?),
            }
        }
        super::rename_reserved(self, from, to)
    }

    pub(super) fn remove(&self, name: &str) -> io::Result<()> {
        Ok(fs::unlinkat(&self.0, name, AtFlags::empty())?)
    }

    pub(super) fn remove_child(&self, name: &str) -> io::Result<()> {
        Ok(fs::unlinkat(&self.0, name, AtFlags::REMOVEDIR)?)
    }

    /// All names that are a text, with their kinds. A name that goes away meanwhile is left out.
    pub(super) fn names(&self) -> io::Result<Vec<(String, Kind)>> {
        let flags = OFlags::RDONLY | FOLDER;
        let mut names = Vec::new();
        for entry in Dir::new(fs::openat(&self.0, ".", flags, Mode::empty())?)? {
            let entry = entry?;
            let Some(name) = OsStr::from_bytes(entry.file_name().to_bytes()).to_str() else {
                continue;
            };
            if matches!(name, "." | "..") {
                continue;
            }
            let kind = match entry.file_type() {
                // Not every file system says it in the list.
                FileType::Unknown => self.kind_of(name),
                known => Ok(kind(known)),
            };
            if let Ok(kind) = kind {
                names.push((name.to_owned(), kind));
            }
        }
        Ok(names)
    }
}

fn kind(kind: FileType) -> Kind {
    match kind {
        FileType::RegularFile => Kind::File,
        FileType::Directory => Kind::Directory,
        FileType::Symlink => Kind::Link,
        _ => Kind::Other,
    }
}

/// True for a link.
pub(super) fn is_link(data: &std::fs::Metadata) -> bool {
    data.file_type().is_symlink()
}
