//! Small helpers for files.

use std::fs;
use std::path::Path;

use serde::de::DeserializeOwned;

use crate::error::Error;

/// Reads a text file.
pub fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path).map_err(Error::file(path))
}

/// Reads a TOML file.
pub fn read_toml<T: DeserializeOwned>(path: &Path) -> Result<T, Error> {
    toml::from_str(&read(path)?).map_err(|source| Error::Toml {
        path: path.to_owned(),
        source,
    })
}

/// Lists the files below a folder that have the extension, sorted, with `/` in the path on each system.
/// A folder that does not exist has no files.
pub fn below(folder: &Path, extension: &str) -> Result<Vec<String>, Error> {
    let mut found = Vec::new();
    if folder.is_dir() {
        collect(folder, "", extension, &mut found)?;
    }
    found.sort();
    Ok(found)
}

fn collect(
    folder: &Path,
    prefix: &str,
    extension: &str,
    found: &mut Vec<String>,
) -> Result<(), Error> {
    for entry in fs::read_dir(folder).map_err(Error::file(folder))? {
        let entry = entry.map_err(Error::file(folder))?;
        let path = entry.path();
        let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
        if path.is_dir() {
            collect(&path, &format!("{name}/"), extension, found)?;
        } else if path.extension().is_some_and(|found| found == extension) {
            found.push(name);
        }
    }
    Ok(())
}
