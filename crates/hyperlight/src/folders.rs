//! The folders of one sandbox on this computer.

use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use agent_framework_tools::sandbox::is_link;
use tempfile::TempDir;

/// The files of a sandbox. All of them go away with it.
///
/// Code of a model filled the output, so removing it follows no link and also works for a folder of any depth.
#[derive(Debug)]
pub struct Folders {
    base: TempDir,
    /// The number of the next folder in the trash.
    next: u64,
}

impl Folders {
    /// Makes empty folders that only this user can read.
    ///
    /// # Errors
    ///
    /// The disk refused it.
    pub fn new() -> io::Result<Self> {
        let folders = Self {
            base: tempfile::Builder::new().prefix("hyperlight-").tempdir()?,
            next: 0,
        };
        for folder in [folders.input(), folders.output(), folders.trash()] {
            fs::create_dir(folder)?;
        }
        Ok(folders)
    }

    /// What the code can read.
    #[must_use]
    pub fn input(&self) -> PathBuf {
        self.base.path().join("input")
    }

    /// What the code can write.
    #[must_use]
    pub fn output(&self) -> PathBuf {
        self.base.path().join("output")
    }

    fn trash(&self) -> PathBuf {
        self.base.path().join("trash")
    }

    /// Empties the output. Folders only move away, so this is fast. [`Folders::empty_trash`] removes them.
    ///
    /// # Errors
    ///
    /// Something could not be removed, or there are more than `most` files and folders at the top.
    pub fn clear_output(&mut self, most: usize) -> io::Result<()> {
        let output = self.output();
        for (count, entry) in fs::read_dir(&output)?.enumerate() {
            if count >= most {
                let text = format!("the output has more than {most} files and folders");
                return Err(io::Error::other(text));
            }
            let entry = entry?;
            self.remove(&entry.path(), &entry.metadata()?)?;
        }
        Ok(())
    }

    /// Removes a file or a link, or moves a folder into the trash.
    fn remove(&mut self, path: &Path, metadata: &Metadata) -> io::Result<()> {
        if !metadata.is_dir() {
            return fs::remove_file(path);
        }
        if is_link(metadata) {
            // Only on Windows: a junction is a folder too.
            return fs::remove_dir(path);
        }
        open_up(path, metadata)?;
        let target = self.trash().join(self.next.to_string());
        self.next += 1;
        fs::rename(path, target)
    }

    /// Removes the folders in the trash. Each folder inside of another one first moves to the top, so no path becomes long.
    ///
    /// # Errors
    ///
    /// Something could not be removed.
    pub fn empty_trash(&mut self) -> io::Result<()> {
        let trash = self.trash();
        loop {
            let mut is_empty = true;
            for folder in fs::read_dir(&trash)? {
                is_empty = false;
                let folder = folder?.path();
                for entry in fs::read_dir(&folder)? {
                    let entry = entry?;
                    self.remove(&entry.path(), &entry.metadata()?)?;
                }
                fs::remove_dir(folder)?;
            }
            if is_empty {
                return Ok(());
            }
        }
    }

    fn remove_all(&mut self) -> io::Result<()> {
        for folder in [self.input(), self.output()] {
            let metadata = folder.symlink_metadata()?;
            self.remove(&folder, &metadata)?;
        }
        self.empty_trash()
    }
}

impl Drop for Folders {
    fn drop(&mut self) {
        if let Err(error) = self.remove_all() {
            tracing::warn!(kind = %error.kind(), "the files of a Hyperlight sandbox could not be removed");
        }
    }
}

/// The code can take away the rights for a folder. Without them, nobody can remove it.
#[cfg(unix)]
fn open_up(path: &Path, metadata: &Metadata) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    if metadata.permissions().mode() & 0o700 == 0o700 {
        return Ok(());
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
#[expect(clippy::unnecessary_wraps, reason = "Unix can fail here")]
fn open_up(_: &Path, _: &Metadata) -> io::Result<()> {
    Ok(())
}
