//! Folders of Windows and other systems. They have no way to open a name from an open folder in safe code.
//!
//! So each name is checked just before its use, and a link that is there is always found. On Windows each folder on the way also stays open
//! without the right for others to delete it: nobody can rename it or put a link in its place until the work is done. Only an empty
//! folder can become a junction while it is open. On other systems somebody can win between the check and the use: a program must not share
//! the root there with one that wants to harm it.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::Kind;

/// The path of a folder that is no link.
pub(super) struct Folder {
    path: PathBuf,
    /// The open folders from the root to this one.
    held: Vec<Arc<File>>,
}

impl Folder {
    /// Opens the root. It must not be a link.
    pub(super) fn open(root: &Path) -> io::Result<Self> {
        Self::below(Vec::new(), root.to_owned())
    }

    pub(super) fn child(&self, name: &str) -> io::Result<Self> {
        Self::below(self.held.clone(), self.path.join(name))
    }

    fn below(mut held: Vec<Arc<File>>, path: PathBuf) -> io::Result<Self> {
        let data = if cfg!(windows) {
            let folder = hold(&path)?;
            let data = folder.metadata()?;
            held.push(Arc::new(folder));
            data
        } else {
            fs::symlink_metadata(&path)?
        };
        match kind(&data) {
            Kind::Directory => Ok(Self { path, held }),
            _ => Err(io::ErrorKind::NotADirectory.into()),
        }
    }

    /// The path of a name in this folder, while no folder on the way is a link.
    fn at(&self, name: &str) -> io::Result<PathBuf> {
        for folder in &self.held {
            if is_link(&folder.metadata()?) {
                return Err(io::ErrorKind::NotADirectory.into());
            }
        }
        Ok(self.path.join(name))
    }

    pub(super) fn make_child(&self, name: &str) -> io::Result<()> {
        fs::create_dir(self.at(name)?)
    }

    pub(super) fn kind(&self, name: &str) -> io::Result<Kind> {
        Ok(kind(&fs::symlink_metadata(self.at(name)?)?))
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
        let file = options.open(self.at(name)?)?;
        self.at(name)?;
        match kind(&file.metadata()?) {
            Kind::File => Ok(file),
            _ => Err(io::Error::other("The path is not a file.")),
        }
    }

    pub(super) fn rename(&self, from: &str, to: &str) -> io::Result<()> {
        use agent_framework_agent::files::{MoveFile, SystemMove};

        let (from, to) = (self.at(from)?, self.at(to)?);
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
        fs::remove_file(self.at(name)?)
    }

    pub(super) fn remove_child(&self, name: &str) -> io::Result<()> {
        fs::remove_dir(self.at(name)?)
    }

    /// All names that are a text, with their kinds. A name that goes away meanwhile is left out.
    pub(super) fn names(&self) -> io::Result<Vec<(String, Kind)>> {
        let mut names = Vec::new();
        for entry in fs::read_dir(self.at("")?)? {
            let entry = entry?;
            // This does not follow a link.
            if let (Ok(name), Ok(data)) = (entry.file_name().into_string(), entry.metadata()) {
                names.push((name, kind(&data)));
            }
        }
        Ok(names)
    }
}

/// Opens a folder, or the link in its place. Until this ends, others can read and write in it, but not rename or delete it.
#[cfg(windows)]
fn hold(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;

    const SHARE_READ_WRITE: u32 = 0x3;
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    /// Windows opens a folder only with it.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;

    OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ_WRITE)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
}

#[cfg(not(windows))]
fn hold(path: &Path) -> io::Result<File> {
    File::open(path)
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
