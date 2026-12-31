//! Folders of this computer that the code can use.

use std::path::{Path, PathBuf};

use agent_framework_tools::code_act::parts::normalize_mount_path;

use super::MontyError;

/// Where the code finds the workspace.
pub const WORKSPACE_PATH: &str = "/input";

/// What the code can do with a mount.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum MountMode {
    /// The code can write, but only in memory. The folder does not change, and the files are lost after the run.
    #[default]
    Overlay,
    /// The code can only read.
    ReadOnly,
    /// The code writes into the folder. New and changed files become part of the result.
    ReadWrite,
}

impl MountMode {
    /// The name in settings.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Overlay => "overlay",
            Self::ReadOnly => "read-only",
            Self::ReadWrite => "read-write",
        }
    }
}

/// A folder of this computer that the code sees under another path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMount {
    host_path: PathBuf,
    mount_path: String,
    mode: MountMode,
    write_limit: Option<u64>,
}

impl FileMount {
    /// A mount whose changes stay in memory.
    ///
    /// # Errors
    ///
    /// The host path is no folder, or the path for the code has `..` or names nothing.
    pub fn new(host_path: impl AsRef<Path>, mount_path: &str) -> Result<Self, MontyError> {
        let mount_path = normalize_mount_path(mount_path);
        Ok(Self {
            host_path: folder(host_path.as_ref())?,
            mount_path: mount_path.map_err(|error| MontyError::Options(error.to_string()))?,
            mode: MountMode::default(),
            write_limit: None,
        })
    }

    /// Sets what the code can do.
    #[must_use]
    pub fn with_mode(mut self, mode: MountMode) -> Self {
        self.mode = mode;
        self
    }

    /// Sets how many bytes the code can write through this mount.
    #[must_use]
    pub fn with_write_limit(mut self, bytes: u64) -> Self {
        self.write_limit = Some(bytes);
        self
    }

    /// The folder on this computer.
    #[must_use]
    pub fn host_path(&self) -> &Path {
        &self.host_path
    }

    /// The path for the code.
    #[must_use]
    pub fn mount_path(&self) -> &str {
        &self.mount_path
    }

    /// What the code can do.
    #[must_use]
    pub const fn mode(&self) -> MountMode {
        self.mode
    }

    /// How many bytes the code can write.
    #[must_use]
    pub const fn write_limit(&self) -> Option<u64> {
        self.write_limit
    }

    /// Whether the code can change the folder.
    pub(crate) fn is_writable(&self) -> bool {
        self.mode == MountMode::ReadWrite
    }
}

/// The real path of a folder, without links.
fn folder(path: &Path) -> Result<PathBuf, MontyError> {
    let real = path.canonicalize();
    let real = real.ok().filter(|path| path.is_dir());
    real.ok_or_else(|| MontyError::NoDirectory(path.to_owned()))
}
