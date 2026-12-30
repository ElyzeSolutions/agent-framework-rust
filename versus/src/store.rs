//! The files: scenarios and expected results.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::layout::readable;
use crate::scenario::Scenario;
use crate::{Error, Result};

/// The folder with `scenarios` and `expected`.
#[derive(Debug, Clone)]
pub struct Store {
    root: PathBuf,
}

/// A scenario with its name and its JSON.
#[derive(Debug, Clone)]
pub struct LoadedScenario {
    /// `<area>/<name>`.
    pub name: String,
    /// The checked form.
    pub scenario: Scenario,
    /// The JSON of the file, for a runner in another process.
    pub json: Value,
}

/// The saved results of one scenario: the mode and its outcome.
type Expected = BTreeMap<String, Value>;

impl Store {
    /// Uses this folder.
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The folder.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Loads and checks all scenarios whose name contains `filter`, in the order of their names.
    ///
    /// # Errors
    ///
    /// Fails on the first file that is not a good scenario.
    pub fn scenarios(&self, filter: &str) -> Result<Vec<LoadedScenario>> {
        let folder = self.root.join("scenarios");
        let mut loaded = Vec::new();
        for area in entries(&folder)? {
            for path in entries(&area)? {
                let name = path
                    .strip_prefix(&folder)
                    .unwrap_or(&path)
                    .with_extension("");
                let name = name.to_string_lossy().replace('\\', "/");
                if name.contains(filter) {
                    loaded.push(load(name, &path)?);
                }
            }
        }
        Ok(loaded)
    }

    /// Reads the saved results of a scenario. A scenario without a file has no results.
    ///
    /// # Errors
    ///
    /// Fails when the file is not JSON.
    pub fn expected(&self, name: &str) -> Result<Expected> {
        let path = self.expected_path(name);
        if path.exists() {
            read_json(&path)
        } else {
            Ok(Expected::new())
        }
    }

    /// Saves the results of a scenario.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be written.
    pub fn save(&self, name: &str, results: &Expected) -> Result<()> {
        let path = self.expected_path(name);
        let results = serde_json::to_value(results).map_err(|source| Error::Format {
            path: path.clone(),
            source,
        })?;
        let text = readable(&results);
        let folder = path.parent().unwrap_or(&self.root);
        fs::create_dir_all(folder)
            .and_then(|()| fs::write(&path, text))
            .map_err(|source| Error::File { path, source })
    }

    /// The names of saved results that have no scenario.
    ///
    /// # Errors
    ///
    /// Fails when a folder cannot be read.
    pub fn orphans(&self) -> Result<Vec<String>> {
        let folder = self.root.join("expected");
        let mut names = Vec::new();
        for area in entries(&folder)? {
            for path in entries(&area)? {
                let relative = path.strip_prefix(&folder).unwrap_or(&path);
                if !self.root.join("scenarios").join(relative).exists() {
                    names.push(
                        relative
                            .with_extension("")
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        Ok(names)
    }

    fn expected_path(&self, name: &str) -> PathBuf {
        self.root.join("expected").join(name).with_extension("json")
    }
}

fn load(name: String, path: &Path) -> Result<LoadedScenario> {
    let json: Value = read_json(path)?;
    let scenario: Scenario = read_json(path)?;
    match scenario.check() {
        Ok(()) => Ok(LoadedScenario {
            name,
            scenario,
            json,
        }),
        Err(reason) => Err(Error::Scenario { name, reason }),
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = fs::read_to_string(path).map_err(|source| Error::File {
        path: path.to_owned(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|source| Error::Format {
        path: path.to_owned(),
        source,
    })
}

/// The entries of a folder in order, without hidden files.
fn entries(folder: &Path) -> Result<Vec<PathBuf>> {
    let failed = |source| Error::File {
        path: folder.to_owned(),
        source,
    };
    let mut paths = Vec::new();
    for entry in fs::read_dir(folder).map_err(failed)? {
        let entry = entry.map_err(failed)?;
        if !entry.file_name().to_string_lossy().starts_with('.') {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}
