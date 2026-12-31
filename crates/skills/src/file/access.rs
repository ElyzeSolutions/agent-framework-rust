//! Opens the files of a skill, and only these.
//!
//! The program chooses a root folder and trusts it. Everything below can be changed by somebody else at any time, also between a check
//! and the use. So there is no check of a path that is used later: the file is opened step by step from the root, no step follows a
//! link, and the text is read from the file that was opened.

use std::ffi::OsString;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use agent_framework_core::types::{Error, ErrorKind, Result};

use crate::frontmatter::invalid;

/// The folder of a skill, with the way to it from the root.
#[derive(Debug, Clone)]
pub(super) struct Folder {
    /// Chosen by the program. It may be a link itself.
    root: PathBuf,
    path: PathBuf,
    /// The names from the root to the folder.
    steps: Vec<OsString>,
}

impl Folder {
    /// The root itself.
    pub(super) fn root(root: PathBuf) -> Self {
        Self {
            path: root.clone(),
            root,
            steps: Vec::new(),
        }
    }

    /// The folder with this name inside.
    pub(super) fn child(&self, name: OsString) -> Self {
        let mut child = self.clone();
        child.path.push(&name);
        child.steps.push(name);
        child
    }

    /// A folder that the program names, below a root that the program trusts.
    pub(super) fn below(root: &Path, folder: &Path) -> Result<Self> {
        for (name, path) in [("skill_dir", folder), ("trusted_root", root)] {
            if !path.is_absolute() {
                return Err(invalid(format!(
                    "{name} must be an absolute path, got: '{}'",
                    path.display()
                )));
            }
        }
        let Some(steps) = steps_between(root, folder) else {
            return Err(invalid(format!(
                "skill_dir '{}' must reside at or beneath trusted_root '{}'.",
                folder.display(),
                root.display()
            )));
        };
        Ok(Self {
            root: root.to_owned(),
            path: folder.to_owned(),
            steps,
        })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    /// Opens a file of the skill. `kind` and `name` are for the error text.
    pub(super) fn open(&self, path: &Path, kind: &str, name: &str) -> Result<File> {
        let refuse = |text: &str| Err(invalid(format!("{kind} file '{name}' {text}")));
        let Some(inside) = steps_between(&self.path, path) else {
            return refuse("references a path outside the skill directory.");
        };
        let steps: Vec<_> = self.steps.iter().chain(&inside).collect();
        match open_below(&self.root, &steps) {
            Ok(file) => Ok(file),
            Err(Refusal::Missing) => refuse(&format!(
                "not found in skill directory '{}'.",
                self.path.display()
            )),
            Err(Refusal::Link) => refuse(
                "has a symbolic link or reparse point in its path; links and reparse points are not allowed.",
            ),
            Err(Refusal::Unreadable(error)) => Err(unreadable(kind, name, error)),
        }
    }
}

/// Reads a text as Python does: UTF-8, and each line ends with `\n`.
pub(super) fn read_text(mut file: File, kind: &str, name: &str) -> Result<String> {
    let mut text = String::new();
    match file.read_to_string(&mut text) {
        Ok(_) if text.contains('\r') => Ok(text.replace("\r\n", "\n").replace('\r', "\n")),
        Ok(_) => Ok(text),
        Err(error) => Err(unreadable(kind, name, error)),
    }
}

fn unreadable(kind: &str, name: &str, error: io::Error) -> Error {
    let text = format!("{kind} file '{name}' cannot be read: {error}");
    Error::new(ErrorKind::Storage, text).with_source(error)
}

/// The names from one folder to a path inside. None: the path is outside.
///
/// It looks only at the text of the two paths. `a/../b` is `b` here, also when `a` is a link.
fn steps_between(folder: &Path, path: &Path) -> Option<Vec<OsString>> {
    let path = without_dots(path);
    let inside = path.strip_prefix(without_dots(folder)).ok()?;
    Some(inside.iter().map(OsString::from).collect())
}

fn without_dots(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            part => result.push(part),
        }
    }
    result
}

/// True for a link and for all that acts as one.
pub(super) fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        /// A junction is no link for Rust, but it leads away too.
        const REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink()
}

/// Why a file is not opened.
enum Refusal {
    /// There is nothing, or no normal file.
    Missing,
    Link,
    Unreadable(io::Error),
}

impl From<io::Error> for Refusal {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Self::Missing,
            _ => Self::Unreadable(error),
        }
    }
}

/// Each step starts at the folder that is open already. A folder that somebody exchanges now has no effect.
#[cfg(unix)]
fn open_below(root: &Path, steps: &[&OsString]) -> Result<File, Refusal> {
    use rustix::fs::{AtFlags, FileType, Mode, OFlags, open, openat, statat};

    let Some((name, folders)) = steps.split_last() else {
        return Err(Refusal::Missing);
    };
    let read = OFlags::RDONLY | OFlags::CLOEXEC;
    let mut folder =
        open(root, read | OFlags::DIRECTORY, Mode::empty()).map_err(io::Error::from)?;
    let step = |folder: &_, name: &OsString, flags| {
        openat(folder, name, read | OFlags::NOFOLLOW | flags, Mode::empty()).map_err(|error| {
            // The systems have different errors for a link, so look what is there.
            match statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::Symlink => {
                    Refusal::Link
                }
                _ => io::Error::from(error).into(),
            }
        })
    };
    for name in folders {
        folder = step(&folder, name, OFlags::DIRECTORY)?;
    }
    // A pipe would stop the program here until somebody writes into it.
    let file = File::from(step(&folder, name, OFlags::NONBLOCK | OFlags::NOCTTY)?);
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(Refusal::Missing)
    }
}

/// Each folder on the way stays open until the file is open, without the right for others to delete it. So nobody can rename it or put
/// a link in its place in this time.
#[cfg(windows)]
fn open_below(root: &Path, steps: &[&OsString]) -> Result<File, Refusal> {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;

    /// Others can read and write, but not delete or rename.
    const SHARE_READ_WRITE: u32 = 0x3;
    /// Opens the link itself, not its target.
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    /// Windows opens a folder only with it.
    const BACKUP_SEMANTICS: u32 = 0x0200_0000;

    let hold = |path: &Path, flags| {
        OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(BACKUP_SEMANTICS | flags)
            .open(path)
    };
    let mut path = root.to_owned();
    let _root = hold(&path, 0)?;
    let mut held = Vec::with_capacity(steps.len());
    for step in steps {
        // `C:` would start a new path, and `file:name` is a hidden part of a file.
        if step.to_string_lossy().contains(':') {
            return Err(Refusal::Missing);
        }
        path.push(step);
        let part = hold(&path, OPEN_REPARSE_POINT)?;
        if is_link(&part.metadata()?) {
            return Err(Refusal::Link);
        }
        held.push(part);
    }
    // An empty folder can become a link without a new name, also while it is open.
    for part in &held {
        if is_link(&part.metadata()?) {
            return Err(Refusal::Link);
        }
    }
    match held.pop() {
        Some(file) if file.metadata()?.is_file() => Ok(file),
        _ => Err(Refusal::Missing),
    }
}

/// There is no safe way to open a file step by step here, so no file is opened.
#[cfg(not(any(unix, windows)))]
fn open_below(_root: &Path, _steps: &[&OsString]) -> Result<File, Refusal> {
    Err(Refusal::Unreadable(io::ErrorKind::Unsupported.into()))
}
