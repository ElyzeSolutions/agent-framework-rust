//! The files with the exact differences of a scenario, one line for each.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use super::Failed;

/// The accepted differences of a scenario. Without a file there are none.
pub(super) fn read(folder: &Path, name: &str) -> Result<Vec<String>, Failed> {
    let path = path_of(folder, name);
    match fs::read_to_string(&path) {
        Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(failed(&path, &error)),
    }
}

/// Saves the differences of a scenario. Without a difference the file goes away.
pub(super) fn write(folder: &Path, name: &str, lines: &[String]) -> Result<(), Failed> {
    let path = path_of(folder, name);
    let done = if lines.is_empty() {
        fs::remove_file(&path).or_else(|error| match error.kind() {
            ErrorKind::NotFound => Ok(()),
            _ => Err(error),
        })
    } else {
        let text = lines.join("\n") + "\n";
        let area = path.parent().unwrap_or(folder);
        fs::create_dir_all(area).and_then(|()| fs::write(&path, text))
    };
    done.map_err(|error| failed(&path, &error))
}

/// The names of all scenarios that have a file.
pub(super) fn names(folder: &Path) -> Result<Vec<String>, Failed> {
    let mut names = Vec::new();
    for area in entries(folder)? {
        for path in entries(&area)? {
            let name = path.strip_prefix(folder).unwrap_or(&path);
            let name = name.with_extension("");
            names.push(name.to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(names)
}

fn entries(folder: &Path) -> Result<Vec<PathBuf>, Failed> {
    let entries = fs::read_dir(folder).map_err(|error| failed(folder, &error))?;
    let paths = entries.map(|entry| entry.map(|entry| entry.path()));
    let mut paths = paths
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| failed(folder, &error))?;
    // A file manager can leave a hidden file there.
    paths.retain(|path| {
        let name = path.file_name().unwrap_or_default();
        !name.to_string_lossy().starts_with('.')
    });
    paths.sort();
    Ok(paths)
}

fn path_of(folder: &Path, name: &str) -> PathBuf {
    folder.join(format!("{name}.txt"))
}

fn failed(path: &Path, error: &std::io::Error) -> Failed {
    format!("{}: {error}", path.display())
}
