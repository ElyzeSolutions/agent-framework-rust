//! The folder of a store, and the way from it to a name.

use std::fs;
use std::io::{self, ErrorKind};
use std::path::{Component, Path, PathBuf};

use super::super::error::{FileError, FileResult};
use super::super::path::{join, split};
use super::{Folder, Kind, is_link};

/// The full path of a root without links. The end of the path can be missing on the disk.
pub(super) fn resolve(root: &Path) -> io::Result<PathBuf> {
    let mut result = PathBuf::new();
    for part in std::path::absolute(root)?.components() {
        match part {
            Component::CurDir => continue,
            Component::ParentDir => {
                result.pop();
                continue;
            }
            Component::Prefix(_) => {
                result.push(part);
                continue;
            }
            Component::RootDir | Component::Normal(_) => result.push(part),
        }
        if let Ok(real) = fs::canonicalize(&result) {
            result = real;
        }
    }
    Ok(result)
}

/// Opens the root. A missing one is `None`.
///
/// The root had no link when the store was made. So a link on its path came later, and could lead to any place.
pub(super) fn open(root: &Path) -> FileResult<Option<Folder>> {
    for before in root.ancestors() {
        match fs::symlink_metadata(before) {
            Ok(data) if !is_link(&data) => (),
            Ok(_) if before == root => return Err(FileError::link()),
            Ok(_) => {
                return Err(FileError::refused(
                    "Invalid path: the resolved path escapes the root directory.",
                ));
            }
            Err(error) if is_missing(&error) => (),
            Err(error) => return Err(error.into()),
        }
    }
    match Folder::open(root) {
        Ok(folder) => Ok(Some(folder)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn is_missing(error: &io::Error) -> bool {
    // Windows has names that it cannot look at, for example the one of a server.
    matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory)
        || cfg!(windows) && error.kind() != ErrorKind::PermissionDenied
}

/// Opens the folder of a clean path. A missing one is `None`.
pub(super) fn walk(root: &Path, directory: &str) -> FileResult<Option<Folder>> {
    let Some(mut folder) = open(root)? else {
        return Ok(None);
    };
    let mut path = String::new();
    for name in parts(directory) {
        path = join(&path, name);
        let Some(child) = child(&folder, &path)? else {
            return Ok(None);
        };
        folder = child;
    }
    Ok(Some(folder))
}

/// Opens the folder of a clean path, and makes what is missing.
pub(super) fn walk_and_make(root: &Path, directory: &str) -> FileResult<Folder> {
    let mut folder = if let Some(folder) = open(root)? {
        folder
    } else {
        fs::create_dir_all(root)?;
        open(root)?.ok_or_else(vanished)?
    };
    let mut path = String::new();
    for name in parts(directory) {
        path = join(&path, name);
        folder = match child(&folder, &path)? {
            Some(child) => child,
            None => {
                match folder.make_child(name) {
                    // Somebody else was faster, and that is fine.
                    Err(error) if error.kind() != ErrorKind::AlreadyExists => {
                        return Err(error.into());
                    }
                    _ => child(&folder, &path)?.ok_or_else(vanished)?,
                }
            }
        };
    }
    Ok(folder)
}

fn parts(directory: &str) -> impl Iterator<Item = &str> {
    directory.split('/').filter(|part| !part.is_empty())
}

/// Somebody removed the folder that we just made.
fn vanished() -> FileError {
    io::Error::from(ErrorKind::NotFound).into()
}

/// Opens the last part of `path` in its folder.
fn child(folder: &Folder, path: &str) -> FileResult<Option<Folder>> {
    let name = split(path).1;
    let error = match folder.child(name) {
        Ok(child) => return Ok(Some(child)),
        Err(error) => error,
    };
    // The systems have different errors for a link and for a file. So we look what is there.
    match kind(folder, path)? {
        None => Ok(None),
        Some(Kind::Directory) => Err(error.into()),
        Some(_) => Err(FileError::ParentIsFile(path.to_owned())),
    }
}

/// What the last part of `path` is in its folder. A link is an error, and a missing name is `None`.
pub(super) fn kind(folder: &Folder, path: &str) -> FileResult<Option<Kind>> {
    match folder.kind(split(path).1) {
        Ok(Kind::Link) => Err(FileError::link()),
        Ok(kind) => Ok(Some(kind)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) if error.kind() == ErrorKind::InvalidFilename => Err(error.into()),
        // What we cannot look at can be a link.
        Err(_) => Err(FileError::Refused(format!(
            "Invalid path: unable to verify whether '{path}' is a symbolic link or reparse point."
        ))),
    }
}
