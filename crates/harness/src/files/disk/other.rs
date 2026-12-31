//! Folders of Windows and other systems. They have no way to open a name from an open folder in safe code.
//!
//! So each name is checked just before its use. A link that is there is always found. Somebody who changes a folder to a link between
//! the check and the use is not: a program must not share the root with one that wants to harm it.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

use super::Kind;

/// The path of a folder that is no link.
pub(super) struct Folder(PathBuf);

impl Folder {
    /// Opens the root. It must not be a link.
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        match kind(&fs::symlink_metadata(root)?) {
            Kind::Directory => Ok(Self(root.to_owned())),
            _ => Err(io::ErrorKind::NotADirectory.into()),
        }
    }

    pub(super) fn child(&self, name: &str) -> io::Result<Self> {
        Self::open(&self.0.join(name))
    }

    pub(super) fn make_child(&self, name: &str) -> io::Result<()> {
        fs::create_dir(self.0.join(name))
    }

    pub(super) fn kind(&self, name: &str) -> io::Result<Kind> {
        Ok(kind(&fs::symlink_metadata(self.0.join(name))?))
    }

    pub(super) fn open_to_read(&self, name: &str) -> io::Result<File> {
        self.open_leaf(name, OpenOptions::new().read(true))
    }

    /// Opens a file without a change of its text.
    pub(super) fn open_to_write(&self, name: &str) -> io::Result<File> {
        self.open_leaf(name, OpenOptions::new().write(true))
    }

    /// Makes a new file. It is an error when the name exists.
    pub(super) fn create(&self, name: &str) -> io::Result<File> {
        self.open_leaf(name, OpenOptions::new().write(true).create_new(true))
    }

    fn open_leaf(&self, name: &str, options: &mut OpenOptions) -> io::Result<File> {
        // Windows then opens the link itself, and not its target.
        #[cfg(windows)]
        std::os::windows::fs::OpenOptionsExt::custom_flags(options, 0x0020_0000);
        let file = options.open(self.0.join(name))?;
        match kind(&file.metadata()?) {
            Kind::File => Ok(file),
            _ => Err(io::Error::other("The path is not a file.")),
        }
    }

    pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        use agent_framework_agent::files::{MoveFile, SystemMove};

        let (from, to) = (self.0.join(from), self.0.join(to));
        let mut waits = SystemMove.waits().iter();
        loop {
            match (SystemMove.move_file(&from, &to), waits.next()) {
                // Another program reads the file for a moment.
                (Err(error), Some(wait)) if error.kind() == io::ErrorKind::PermissionDenied => {
                    std::thread::sleep(*wait);
                }
                (done, _) => return done,
            }
        }
    }

    /// Moves a file to a name that must be free.
    pub(super) fn rename_new(&self, from: &str, to: &str) -> io::Result<()> {
        super::rename_reserved(self, from, to)
    }

    pub(super) fn remove(&self, name: &str) -> io::Result<()> {
        fs::remove_file(self.0.join(name))
    }

    pub(super) fn remove_child(&self, name: &str) -> io::Result<()> {
        fs::remove_dir(self.0.join(name))
    }

    /// All names that are a text, with their kinds. A name that goes away meanwhile is left out.
    pub(super) fn names(&self) -> io::Result<Vec<(String, Kind)>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(&self.0)? {
            let entry = entry?;
            // This does not follow a link.
            if let (Ok(name), Ok(data)) = (entry.file_name().into_string(), entry.metadata()) {
                names.push((name, kind(&data)));
            }
        }
        Ok(names)
    }
}

fn kind(data: &Metadata) -> Kind {
    if is_link(data) {
        Kind::Link
    } else if data.is_dir() {
        Kind::Directory
    } else if data.is_file() {
        Kind::File
    } else {
        Kind::Other
    }
}

/// True for a link. A junction of Windows is one too, though it says that it is a folder.
pub(super) fn is_link(data: &Metadata) -> bool {
    #[cfg(windows)]
    let is_reparse_point = std::os::windows::fs::MetadataExt::file_attributes(data) & 0x400 != 0;
    #[cfg(not(windows))]
    let is_reparse_point = false;
    is_reparse_point || data.file_type().is_symlink()
}
