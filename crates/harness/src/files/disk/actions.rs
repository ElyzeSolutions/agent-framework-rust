//! What a store does with its files. All of it blocks the thread.

use std::fs::{File, Permissions};
use std::io::{self, ErrorKind, Read, Write};
use std::path::Path;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use super::super::error::{FileError, FileResult};
use super::super::path::{is_exact, join, split};
use super::super::search::{FileQuery, timed_out};
use super::super::{EntryKind, FileEntry, WriteMode, glob};
use super::root::{kind, walk, walk_and_make};
use super::{Folder, Kind};

/// Only one task removes a file at a time. Two spellings can be one file, and macOS then lets both of them remove it.
static DELETE: Mutex<()> = Mutex::new(());

/// The names of files that are not complete yet.
const PART_START: &str = ".~af-";
const PART_END: &str = ".tmp";

fn is_part(name: &str) -> bool {
    name.starts_with(PART_START) && name.ends_with(PART_END)
}

pub(super) fn write(root: &Path, path: &str, text: &str, mode: WriteMode) -> FileResult<()> {
    let (directory, name) = split(path);
    let folder = walk_and_make(root, directory)?;
    let rights = match kind(&folder, path)? {
        None => None,
        Some(Kind::Directory) => return Err(FileError::IsDirectory(path.to_owned())),
        Some(Kind::File) if mode == WriteMode::CreateNew => {
            return Err(FileError::AlreadyExists(path.to_owned()));
        }
        Some(Kind::File) => {
            // A move would also replace a file that nobody may change.
            let old = opened(folder.open_to_write(name), &folder, path)?;
            old.map(|file| file.metadata()).transpose()?
        }
        Some(_) => return Err(FileError::Refused(format!("'{path}' is not a file."))),
    };
    let part = format!("{PART_START}{}{PART_END}", uuid::Uuid::new_v4().simple());
    let file = folder.create(&part)?;
    let rights = rights.map(|data| data.permissions());
    let written = fill(file, text, rights).and_then(|()| match mode {
        WriteMode::Replace => folder.rename(&part, name),
        WriteMode::CreateNew => folder.rename_new(&part, name),
    });
    let Err(error) = written else {
        return Ok(());
    };
    // The first error says more than a second one.
    let _ = folder.remove(&part);
    // Somebody can have made the name since we looked.
    match kind(&folder, path)? {
        Some(Kind::Directory) => Err(FileError::IsDirectory(path.to_owned())),
        _ if error.kind() == ErrorKind::AlreadyExists => {
            Err(FileError::AlreadyExists(path.to_owned()))
        }
        _ => Err(error.into()),
    }
}

fn fill(mut file: File, text: &str, rights: Option<Permissions>) -> io::Result<()> {
    // The rights come first: else others could read the text of a private file for a moment.
    if let Some(rights) = rights {
        file.set_permissions(rights)?;
    }
    file.write_all(text.as_bytes())
}

/// An opened file. A missing one is `None`, and a link is an error of its own.
fn opened(file: io::Result<File>, folder: &Folder, path: &str) -> FileResult<Option<File>> {
    match file {
        Ok(file) => Ok(Some(file)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        // Somebody can have changed the file to a link since we looked.
        Err(error) => match kind(folder, path)? {
            Some(_) => Err(error.into()),
            None => Ok(None),
        },
    }
}

/// The folder of a path when the path is a file.
fn folder_of_file(root: &Path, path: &str) -> FileResult<Option<Folder>> {
    let Some(folder) = walk(root, split(path).0)? else {
        return Ok(None);
    };
    let is_file = kind(&folder, path)? == Some(Kind::File);
    Ok(is_file.then_some(folder))
}

pub(super) fn read(root: &Path, path: &str) -> FileResult<Option<String>> {
    let Some(folder) = folder_of_file(root, path)? else {
        return Ok(None);
    };
    let name = split(path).1;
    let Some(mut file) = opened(folder.open_to_read(name), &folder, path)? else {
        return Ok(None);
    };
    if !file.metadata()?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let text = String::from_utf8(bytes).map_err(|_| {
        FileError::Refused(format!(
            "File '{name}' is not UTF-8 text and cannot be read."
        ))
    })?;
    Ok(Some(text))
}

pub(super) fn has_file(root: &Path, path: &str) -> FileResult<bool> {
    Ok(folder_of_file(root, path)?.is_some())
}

pub(super) fn delete(root: &Path, path: &str) -> FileResult<bool> {
    let _one = DELETE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(folder) = folder_of_file(root, path)? else {
        return Ok(false);
    };
    match folder.remove(split(path).1) {
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        done => Ok(done.map(|()| true)?),
    }
}

/// Opens a directory. A missing one is `None`, and a file too.
fn directory(root: &Path, path: &str) -> FileResult<Option<Folder>> {
    match walk(root, path) {
        Err(FileError::ParentIsFile(file)) if file == path => Ok(None),
        found => found,
    }
}

/// The files and directories of the folder with this path, sorted by their names. Only names that a caller can use are there.
fn entries(folder: &Folder, path: &str) -> io::Result<Vec<(String, EntryKind)>> {
    let names = folder.names()?.into_iter();
    let names = names.filter(|(name, _)| is_exact(&join(path, name)));
    let known = names.filter_map(|(name, kind)| match kind {
        Kind::Directory => Some((name, EntryKind::Directory)),
        Kind::File if !is_part(&name) => Some((name, EntryKind::File)),
        _ => None,
    });
    let mut known: Vec<_> = known.collect();
    known.sort_unstable_by(|one, other| one.0.cmp(&other.0));
    Ok(known)
}

pub(super) fn list(root: &Path, path: &str) -> FileResult<Vec<FileEntry>> {
    let Some(folder) = directory(root, path)? else {
        return Ok(Vec::new());
    };
    let entries = entries(&folder, path)?.into_iter();
    let mut entries: Vec<_> = entries
        .map(|(name, kind)| FileEntry { name, kind })
        .collect();
    // The sort is stable, so the names stay in order.
    entries.sort_by_key(|entry| entry.kind == EntryKind::File);
    Ok(entries)
}

pub(super) fn create_directory(root: &Path, path: &str) -> FileResult<()> {
    match walk_and_make(root, path) {
        Err(FileError::ParentIsFile(file)) => Err(FileError::AlreadyExists(file)),
        made => made.map(drop),
    }
}

pub(super) fn delete_directory(root: &Path, path: &str) -> FileResult<bool> {
    // The root is not a directory that a caller made.
    if path.is_empty() {
        return Ok(false);
    }
    let Some(folder) = walk(root, split(path).0)? else {
        return Ok(false);
    };
    // The system refuses a directory with names in it, and that is the only check that nobody can pass by.
    let is_directory = kind(&folder, path)? == Some(Kind::Directory);
    Ok(is_directory && folder.remove_child(split(path).1).is_ok())
}

/// Walks through the directories for a search.
pub(super) fn find(root: &Path, path: &str, query: &FileQuery) -> FileResult<Vec<String>> {
    let end = Instant::now().checked_add(query.limits.time);
    let glob = query.glob();
    let mut names = Vec::new();
    let mut open = vec![String::new()];
    while let Some(place) = open.pop() {
        // The caller left when the time is over, so the walk must end too.
        if end.is_some_and(|end| Instant::now() >= end) {
            return Err(timed_out(query.limits.time));
        }
        let here = join(path, &place);
        let folder = match directory(root, &here) {
            Ok(Some(folder)) => folder,
            Ok(None) => continue,
            // Somebody changed the directory to a link since we saw it.
            Err(FileError::Refused(_)) if !place.is_empty() => continue,
            Err(error) => return Err(error),
        };
        for (name, kind) in entries(&folder, &here)? {
            let name = join(&place, &name);
            match kind {
                EntryKind::Directory if query.is_recursive => open.push(name),
                EntryKind::File if glob::takes(glob.as_ref(), &name) => names.push(name),
                _ => (),
            }
        }
    }
    names.sort_unstable();
    Ok(names)
}
