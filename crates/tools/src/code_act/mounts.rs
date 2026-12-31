//! Folders that the code can use, and the files that it writes there.

use std::collections::BTreeMap;
use std::fs::{File, Metadata};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use agent_framework_core::types::Content;

use super::{CodeActError, CodeActLimits};

/// Code can write a million files. The model gets a line about each of the first ones only.
const MOST_FILES: usize = 1000;

/// What the code should do with a mount. It is only a word for the model: nothing stops code that writes into a mount for reading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MountMode {
    /// The code only reads. Nobody looks for written files.
    ReadOnly,
    /// The code also writes. New and changed files become part of the result.
    #[default]
    ReadWrite,
}

/// A folder or a file of this computer that the model knows under another name.
///
/// The code uses the real path. The other name is for the model, and it labels the written files. Only a real sandbox can hide the other
/// files of this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMount {
    host_path: PathBuf,
    mount_path: String,
    mode: MountMode,
    write_limit: Option<u64>,
}

impl FileMount {
    /// A mount for reading and writing.
    ///
    /// # Errors
    ///
    /// A path is empty.
    pub fn new(
        host_path: impl Into<PathBuf>,
        mount_path: impl Into<String>,
    ) -> Result<Self, CodeActError> {
        let (host_path, mount_path) = (host_path.into(), mount_path.into());
        if host_path.to_string_lossy().trim().is_empty() {
            return Err(wrong("the host path of a mount must not be empty"));
        }
        if mount_path.trim().is_empty() {
            return Err(wrong("the path of a mount must not be empty"));
        }
        Ok(Self {
            host_path,
            mount_path,
            mode: MountMode::default(),
            write_limit: None,
        })
    }

    /// Sets what the code should do with it.
    #[must_use]
    pub fn with_mode(mut self, mode: MountMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets how many bytes of files the result gets from this mount. Without it, this is the limit of one file.
    #[must_use]
    pub fn with_write_limit(mut self, bytes: u64) -> Self {
        self.write_limit = Some(bytes);
        self
    }

    /// The path on this computer.
    #[must_use]
    pub fn host_path(&self) -> &Path {
        &self.host_path
    }

    /// The name for the model.
    #[must_use]
    pub fn mount_path(&self) -> &str {
        &self.mount_path
    }

    /// What the code should do with it.
    #[must_use]
    pub const fn mode(&self) -> MountMode {
        self.mode
    }

    /// How many bytes of files the result gets from this mount.
    #[must_use]
    pub const fn write_limit(&self) -> Option<u64> {
        self.write_limit
    }

    /// The same mount with a full host path and a clean name.
    ///
    /// # Errors
    ///
    /// The host path does not exist, or the name leads out of its place.
    pub fn normalized(&self) -> Result<Self, CodeActError> {
        let mount_path = normalize_mount_path(&self.mount_path)?;
        let host_path = std::path::absolute(&self.host_path);
        let host_path = host_path.map_err(CodeActError::io("the host path of a mount is wrong"))?;
        if !host_path.exists() {
            return Err(CodeActError::MissingMount(host_path));
        }
        Ok(Self {
            host_path,
            mount_path,
            ..self.clone()
        })
    }
}

/// A clean full path with `/`.
///
/// # Errors
///
/// The path has `..`, or it names nothing.
pub fn normalize_mount_path(path: &str) -> Result<String, CodeActError> {
    let path = path.trim().replace('\\', "/");
    let mut clean = String::new();
    for part in path.split('/').filter(|part| !matches!(*part, "" | ".")) {
        if part == ".." {
            return Err(wrong("the path of a mount must not contain '..'"));
        }
        clean.push('/');
        clean.push_str(part);
    }
    if clean.is_empty() {
        return Err(wrong("the path of a mount must name a file or a folder"));
    }
    Ok(clean)
}

fn wrong(text: &str) -> CodeActError {
    CodeActError::Options(text.to_owned())
}

/// The size and the time of the last change.
type State = (u64, Option<SystemTime>);

/// The files of the writable mounts before the code runs.
#[derive(Debug, Clone, Default)]
pub struct MountSnapshot(BTreeMap<String, BTreeMap<String, State>>);

impl MountSnapshot {
    /// Looks at all writable mounts. It blocks the thread.
    #[must_use]
    pub fn take(mounts: &[FileMount]) -> Self {
        let mounts = mounts
            .iter()
            .filter(|mount| mount.mode == MountMode::ReadWrite);
        let files = |mount: &FileMount| {
            let files = files(&mount.host_path).into_iter();
            files.map(|(name, found)| (name, found.state)).collect()
        };
        Self(
            mounts
                .map(|mount| (mount.mount_path.clone(), files(mount)))
                .collect(),
        )
    }

    /// The number of files in a mount. `None` when the mount is not writable.
    #[must_use]
    pub fn count(&self, mount_path: &str) -> Option<usize> {
        self.0.get(mount_path).map(BTreeMap::len)
    }

    /// The files that are new or changed now, as contents with their `path`. A text stands for a file that is too large. It blocks the thread.
    #[must_use]
    pub fn written(&self, mounts: &[FileMount], limits: &CodeActLimits) -> Vec<Content> {
        let mut contents = Vec::new();
        let mut left_out = 0_usize;
        let mut total = 0_u64;
        for mount in mounts {
            if mount.mode != MountMode::ReadWrite {
                continue;
            }
            let before = self.0.get(&mount.mount_path);
            let of_mount = mount.write_limit.unwrap_or(limits.file);
            let mut used = 0_u64;
            for (name, found) in files(&mount.host_path) {
                if before.is_some_and(|before| before.get(&name) == Some(&found.state)) {
                    continue;
                }
                if contents.len() >= MOST_FILES {
                    left_out += 1;
                    continue;
                }
                let path = match name.as_str() {
                    // The mount is a file.
                    "" => mount.mount_path.clone(),
                    name => format!("{}/{name}", mount.mount_path.trim_end_matches('/')),
                };
                let size = found.state.0;
                let reason = if size > limits.file {
                    "exceeds per-file capture limit"
                } else if used.saturating_add(size) > of_mount {
                    "per-mount capture limit reached"
                } else if total.saturating_add(size) > limits.all_files {
                    "total capture limit reached"
                } else if let Ok(bytes) = read(&found.path, size) {
                    used += size;
                    total += size;
                    let mut content = Content::data(bytes, media_type(&name, &found.path));
                    let properties = &mut content.additional_properties;
                    properties.insert("path".to_owned(), path.into());
                    contents.push(content);
                    continue;
                } else {
                    "cannot be read"
                };
                contents.push(Content::text(format!("[file {path} omitted: {reason}]")));
            }
        }
        if left_out > 0 {
            let text = format!("[{left_out} more files omitted: too many files]");
            contents.push(Content::text(text));
        }
        contents
    }
}

struct Found {
    path: PathBuf,
    state: State,
}

/// All files below a folder with their names in it, in alphabetical order. Links are left out: they can lead anywhere.
fn files(root: &Path) -> BTreeMap<String, Found> {
    let mut files = BTreeMap::new();
    let mut add = |name: String, path: PathBuf, metadata: &Metadata| {
        let state = (metadata.len(), metadata.modified().ok());
        files.insert(name, Found { path, state });
    };
    match root.metadata() {
        Ok(metadata) if metadata.is_file() => {
            add(String::new(), root.to_owned(), &metadata);
            return files;
        }
        _ => {}
    }
    let mut folders = vec![(String::new(), root.to_owned())];
    while let Some((prefix, folder)) = folders.pop() {
        // The code can remove a folder, or take away the right to read it.
        let Ok(entries) = folder.read_dir() else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if metadata.is_dir() {
                folders.push((format!("{name}/"), entry.path()));
            } else if metadata.is_file() {
                add(name, entry.path(), &metadata);
            }
        }
    }
    files
}

/// Never reads more than the size that was allowed, also when the file grows now.
fn read(path: &Path, size: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(size).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn media_type(name: &str, path: &Path) -> &'static str {
    let name = if name.is_empty() {
        path
    } else {
        Path::new(name)
    };
    let extension = name.extension().unwrap_or_default();
    match extension.to_string_lossy().to_lowercase().as_str() {
        "txt" => "text/plain",
        "json" => "application/json",
        "xml" => "application/xml",
        "html" => "text/html",
        "css" => "text/css",
        "js" => "application/javascript",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "csv" => "text/csv",
        "md" => "text/markdown",
        "py" => "text/x-python",
        "cs" => "text/x-csharp",
        _ => "application/octet-stream",
    }
}
