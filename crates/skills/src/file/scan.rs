//! Looks for skills and their files.
//!
//! Nothing here follows a link below the root, and what cannot be inspected is left out. The result is only a list of names. Each file is
//! checked again when it is opened, see [`Folder::open`].

use std::ffi::OsString;
use std::io;
use std::path::Path;

use tracing::warn;

use super::access::{Folder, is_link};

/// The file that makes a folder a skill.
pub(super) const SKILL_FILE: &str = "SKILL.md";
/// How many levels below a root a skill can be.
const MAX_SKILL_DEPTH: usize = 2;

enum Kind {
    Folder,
    File,
    /// A pipe, a device and so on.
    Special,
}

/// The folders with a skill below this root, in the order of their names.
///
/// A folder inside of a skill belongs to this skill, also when it has a `SKILL.md`.
pub(super) fn skill_folders(root: Folder) -> Vec<Folder> {
    let mut found = Vec::new();
    let mut waiting = vec![(root, 0)];
    while let Some((folder, depth)) = waiting.pop() {
        match folder.path().join(SKILL_FILE).symlink_metadata() {
            Ok(file) if is_link(&file) => {
                // Safe in a log: `folder` is a folder of the program.
                warn!(
                    "Skipping skill directory '{}': '{SKILL_FILE}' is a symbolic link or reparse point",
                    folder.path().display()
                );
                continue;
            }
            Ok(file) if file.is_file() => {
                found.push(folder);
                continue;
            }
            Err(error) if !is_missing(&error) => {
                // Safe in a log: `folder` is a folder of the program.
                warn!(
                    "Skipping skill directory '{}': '{SKILL_FILE}' could not be inspected",
                    folder.path().display()
                );
                continue;
            }
            Ok(_) | Err(_) => {}
        }
        if depth == MAX_SKILL_DEPTH {
            continue;
        }
        let Ok(entries) = entries(folder.path()) else {
            continue;
        };
        for (name, kind) in entries {
            if matches!(kind, Kind::Folder) {
                waiting.push((folder.child(name), depth + 1));
            }
        }
    }
    // The first skill with a name wins, so the order must not depend on the disk.
    found.sort_by(|a, b| a.path().cmp(b.path()));
    found
}

/// The files of a skill, with `/` between the names, in the order of the text. `depth` 1 is the folder itself.
pub(super) fn files(skill: &Folder, depth: usize) -> Vec<String> {
    let mut found = Vec::new();
    let mut waiting = vec![(skill.path().to_owned(), String::new(), 1)];
    while let Some((folder, prefix, level)) = waiting.pop() {
        let Ok(entries) = entries(&folder) else {
            // Safe in a log: `folder` and `skill` are folders of the program.
            warn!(
                "Failed to list directory '{}' in skill directory '{}'; skipping.",
                folder.display(),
                skill.path().display()
            );
            continue;
        };
        for (name, kind) in entries {
            // The model writes the name, so it must be a text.
            let Some(text) = name.to_str() else {
                // Safe in a log: `join` gives a file of the program.
                warn!(
                    "Skipping '{}': its name is no Unicode",
                    folder.join(&name).display()
                );
                continue;
            };
            let inside = format!("{prefix}{text}");
            match kind {
                Kind::Folder if level < depth => {
                    waiting.push((folder.join(&name), format!("{inside}/"), level + 1));
                }
                Kind::File if !text.eq_ignore_ascii_case(SKILL_FILE) => found.push(inside),
                Kind::Folder | Kind::File | Kind::Special => {}
            }
        }
    }
    found.sort();
    found
}

/// What is in a folder, without links and without what cannot be inspected.
fn entries(folder: &Path) -> io::Result<Vec<(OsString, Kind)>> {
    let mut entries = Vec::new();
    for entry in folder.read_dir()? {
        let path = entry?.path();
        let Some(name) = path.file_name() else {
            continue;
        };
        match path.symlink_metadata() {
            Ok(entry) if !is_link(&entry) => {
                let kind = if entry.is_dir() {
                    Kind::Folder
                } else if entry.is_file() {
                    Kind::File
                } else {
                    Kind::Special
                };
                entries.push((name.to_owned(), kind));
            }
            // Safe in a log: `path` is a file of the program.
            _ => warn!(
                "Skipping '{}': it is a symbolic link or reparse point, or could not be inspected",
                path.display()
            ),
        }
    }
    Ok(entries)
}

fn is_missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}
