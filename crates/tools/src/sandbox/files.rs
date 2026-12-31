//! Files in a folder that code of a model can write. The code can put a link there at any time, so nothing here follows one.

#[cfg_attr(not(unix), path = "files/other.rs")]
#[cfg_attr(unix, path = "files/unix.rs")]
mod system;

use std::fs::Metadata;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use crate::code_act::media_type;

/// How much of a folder [`walk`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalkLimits {
    /// The most files and folders.
    pub entries: usize,
    /// The most folders inside of each other.
    pub depth: usize,
}

/// Why a list of files is not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WalkProblem {
    /// There are more files and folders than the limit.
    Entries,
    /// A folder is too deep.
    Depth,
    /// Something could not be read.
    Unreadable,
}

/// The files of a folder.
#[derive(Debug, Default)]
pub struct Walk {
    /// The real files, in the order of their paths.
    pub files: Vec<FoundFile>,
    /// The real folders below it.
    pub folders: Vec<String>,
    /// A link that was left out, when there is one.
    pub link: Option<String>,
    /// The first reason why files can be missing.
    pub problem: Option<WalkProblem>,
}

/// A real file below a folder.
#[derive(Debug, Clone)]
pub struct FoundFile {
    name: String,
    metadata: Metadata,
}

impl FoundFile {
    /// The file with this path below a folder. `None` when it is not there, or when it is a link or no file.
    #[must_use]
    pub fn at(root: &Path, name: &str) -> Option<Self> {
        let metadata = root.join(name).symlink_metadata().ok()?;
        let is_real = metadata.is_file() && !is_link(&metadata);
        is_real.then(|| Self {
            name: name.to_owned(),
            metadata,
        })
    }

    /// The path below the folder, with `/`.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The bytes when it was found.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.metadata.len()
    }

    /// The size and the time of the last change. When both are the same, the file is most probably the same.
    #[must_use]
    pub fn state(&self) -> (u64, Option<SystemTime>) {
        (self.metadata.len(), self.metadata.modified().ok())
    }

    /// The media type for the ending of the name.
    #[must_use]
    pub fn media_type(&self) -> &'static str {
        media_type(Path::new(&self.name))
    }
}

/// What came of reading a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRead {
    /// The whole file.
    Bytes(Vec<u8>),
    /// It has more bytes than allowed.
    TooLarge,
    /// It is gone, it is another file now, or a link is in the way.
    Gone,
}

/// True for a link. A junction of Windows is one too, though it says that it is a folder.
#[must_use]
pub fn is_link(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    let is_reparse_point =
        std::os::windows::fs::MetadataExt::file_attributes(metadata) & 0x400 != 0;
    #[cfg(not(windows))]
    let is_reparse_point = false;
    is_reparse_point || metadata.file_type().is_symlink()
}

/// All real files below a folder. Links, pipes and devices are left out, and the folder itself must be no link. It blocks the thread.
#[must_use]
pub fn walk(root: &Path, limits: WalkLimits) -> Walk {
    let mut walk = Walk::default();
    let problem = |walk: &mut Walk, problem| {
        walk.problem.get_or_insert(problem);
    };
    match root.symlink_metadata() {
        Ok(metadata) if is_link(&metadata) => return walk,
        Ok(_) => {}
        Err(_) => problem(&mut walk, WalkProblem::Unreadable),
    }
    let mut left = limits.entries;
    let mut folders: Vec<(String, PathBuf, usize)> = vec![(String::new(), root.to_owned(), 0)];
    'all: while let Some((prefix, folder, depth)) = folders.pop() {
        let Ok(entries) = folder.read_dir() else {
            problem(&mut walk, WalkProblem::Unreadable);
            continue;
        };
        for entry in entries {
            if left == 0 {
                problem(&mut walk, WalkProblem::Entries);
                break 'all;
            }
            left -= 1;
            // This does not follow a link.
            let found = entry.and_then(|entry| entry.metadata().map(|metadata| (entry, metadata)));
            let Ok((entry, metadata)) = found else {
                problem(&mut walk, WalkProblem::Unreadable);
                continue;
            };
            // Nobody can ask for a file whose name is no text.
            let Ok(name) = entry.file_name().into_string() else {
                problem(&mut walk, WalkProblem::Unreadable);
                continue;
            };
            let name = format!("{prefix}{name}");
            if is_link(&metadata) {
                walk.link.get_or_insert(name);
                continue;
            }
            if metadata.is_dir() {
                if depth >= limits.depth {
                    problem(&mut walk, WalkProblem::Depth);
                } else {
                    folders.push((format!("{name}/"), entry.path(), depth + 1));
                    walk.folders.push(name);
                }
            } else if metadata.is_file() {
                walk.files.push(FoundFile { name, metadata });
            }
        }
    }
    let files = &mut walk.files;
    files.sort_by(|one, other| Path::new(&one.name).cmp(Path::new(&other.name)));
    walk
}

/// Reads a file that [`walk`] found, when it is still the same one. It never takes more than `most` bytes, also when the file grows now. It
/// blocks the thread.
#[must_use]
pub fn read_found(root: &Path, file: &FoundFile, most: u64) -> FileRead {
    let read = || -> io::Result<FileRead> {
        let parts = Path::new(&file.name).components();
        let parts = parts.map(|part| match part {
            Component::Normal(part) => Ok(part),
            _ => Err(io::Error::from(io::ErrorKind::InvalidInput)),
        });
        let parts = parts.collect::<io::Result<Vec<_>>>()?;
        let open = system::open(root, &parts)?;
        let metadata = open.metadata()?;
        if !metadata.is_file() || !system::is_same(&metadata, &file.metadata) {
            return Ok(FileRead::Gone);
        }
        if metadata.len() > most {
            return Ok(FileRead::TooLarge);
        }
        let mut bytes = Vec::new();
        open.take(most.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > most {
            return Ok(FileRead::TooLarge);
        }
        Ok(FileRead::Bytes(bytes))
    };
    read().unwrap_or(FileRead::Gone)
}
