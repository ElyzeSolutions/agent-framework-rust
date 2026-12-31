//! The files that the code wrote into a folder of this computer.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use agent_framework_core::types::Content;
use agent_framework_tools::sandbox::{FileRead, FoundFile, WalkLimits, read_found, walk};

use super::FileMount;

const OMITTED: &str = "[files omitted: capture file-count or byte limits exceeded]";

/// How much of the written files becomes part of the result, for all mounts together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureLimits {
    /// The number of files.
    pub files: usize,
    /// The bytes of one file.
    pub file_bytes: u64,
    /// The bytes of all files.
    pub all_bytes: u64,
    /// How much of a mount is looked at.
    pub walk: WalkLimits,
}

impl Default for CaptureLimits {
    /// 20 files, 5 MiB for one and 20 MiB for all. A mount can have 200 000 files and folders, 64 deep.
    fn default() -> Self {
        Self {
            files: 20,
            file_bytes: 5 * 1024 * 1024,
            all_bytes: 20 * 1024 * 1024,
            walk: WalkLimits {
                entries: 200_000,
                depth: 64,
            },
        }
    }
}

type State = (u64, Option<SystemTime>);

#[derive(Debug, Clone, Default)]
struct MountState {
    files: BTreeMap<String, State>,
    /// Without all files, a file that is not in the list can still be an old one.
    is_complete: bool,
}

/// The files of the writable mounts before the code runs.
#[derive(Debug, Clone, Default)]
pub struct MountStates(BTreeMap<String, MountState>);

impl MountStates {
    /// Looks at all writable mounts. It blocks the thread.
    #[must_use]
    pub fn take(mounts: &[FileMount], limits: &CaptureLimits) -> Self {
        let mounts = mounts.iter().filter(|mount| mount.is_writable());
        let states = mounts.map(|mount| {
            let found = walk(mount.host_path(), limits.walk);
            let files = found.files.iter();
            let state = MountState {
                is_complete: found.problem.is_none(),
                files: files
                    .map(|file| (file.name().to_owned(), file.state()))
                    .collect(),
            };
            (mount.mount_path().to_owned(), state)
        });
        Self(states.collect())
    }

    /// The names of the files in a mount. `None` when the mount is not writable.
    #[must_use]
    pub fn files(&self, mount_path: &str) -> Option<Vec<&str>> {
        let state = self.0.get(mount_path)?;
        Some(state.files.keys().map(String::as_str).collect())
    }

    /// The files that are new or changed now, as contents with their `path`. A line at the end says when some are missing. It blocks the thread.
    #[must_use]
    pub fn written(&self, mounts: &[FileMount], limits: &CaptureLimits) -> Vec<Content> {
        self.written_with(mounts, limits, read_found)
    }

    /// The same with another way to read a file. The numbers are the most bytes that it can give.
    #[must_use]
    pub fn written_with(
        &self,
        mounts: &[FileMount],
        limits: &CaptureLimits,
        mut read: impl FnMut(&Path, &FoundFile, u64) -> FileRead,
    ) -> Vec<Content> {
        let mut contents = Vec::new();
        let mut left = limits.all_bytes;
        let mut is_omitted = false;
        'all: for mount in mounts.iter().filter(|mount| mount.is_writable()) {
            let before = self.0.get(mount.mount_path());
            let found = walk(mount.host_path(), limits.walk);
            is_omitted |= found.problem.is_some();
            for file in &found.files {
                match before.map(|before| (before.files.get(file.name()), before.is_complete)) {
                    Some((Some(state), _)) if *state == file.state() => continue,
                    Some((None, false)) => {
                        is_omitted = true;
                        continue;
                    }
                    _ => {}
                }
                if contents.len() >= limits.files {
                    is_omitted = true;
                    break 'all;
                }
                let most = limits.file_bytes.min(left);
                if file.size() > most {
                    is_omitted = true;
                    continue;
                }
                match read(mount.host_path(), file, most) {
                    FileRead::Bytes(bytes) => {
                        left = left.saturating_sub(bytes.len() as u64);
                        let path = format!("{}/{}", mount.mount_path(), file.name());
                        let content = Content::data(bytes, file.media_type());
                        contents.push(content.with_property("path", path));
                    }
                    FileRead::TooLarge => is_omitted = true,
                    FileRead::Gone => {}
                }
            }
        }
        if is_omitted {
            contents.push(Content::text(OMITTED));
        }
        contents
    }
}
