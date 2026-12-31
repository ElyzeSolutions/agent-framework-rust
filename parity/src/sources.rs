//! The versions of Microsoft's projects that we compare with, from `sources.toml`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::error::Error;
use crate::files;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Python,
    Dotnet,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub name: String,
    pub language: Language,
    pub repository: String,
    /// A tag, or a branch for a project without versions. `revision` decides what we compare with.
    pub tag: String,
    pub revision: String,
    /// The licence of the source. It is here for the reader.
    #[serde(rename = "license")]
    pub _license: String,
    pub folder: String,
    pub packages: Vec<String>,
    #[serde(default)]
    pub not_tests: Vec<NotTests>,
}

/// Names that look like tests. A person decided that they are none.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotTests {
    /// It is here for the reader.
    #[serde(rename = "reason")]
    pub _reason: String,
    /// `core/tests/core/test_types.py::TestX`
    pub names: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourcesFile {
    source: Vec<Source>,
}

impl Source {
    /// The folder of a package in the clone.
    pub fn below(&self, package: &str) -> String {
        format!("{}/{package}", self.folder)
    }
}

pub fn read(parity: &Path) -> Result<Vec<Source>, Error> {
    let file: SourcesFile = files::read_toml(&parity.join("sources.toml"))?;
    Ok(file.source)
}

/// Finds the clone of each source and checks it. `given` holds the clones that the caller has, by source name.
pub fn clones(
    root: &Path,
    sources: &[Source],
    given: &BTreeMap<String, PathBuf>,
) -> Result<Vec<PathBuf>, Error> {
    if let Some(name) = given
        .keys()
        .find(|name| !sources.iter().any(|source| source.name == **name))
    {
        return Err(Error::Usage(format!("sources.toml has no source `{name}`")));
    }
    let clone = |source: &Source| {
        let own = || cache(root).join(&source.name);
        let folder = given.get(&source.name).cloned().unwrap_or_else(own);
        check(source, &folder)?;
        Ok(folder)
    };
    sources.iter().map(clone).collect()
}

/// Makes a shallow clone of each source that the caller did not give and that is not there yet.
pub fn fetch(
    root: &Path,
    sources: &[Source],
    given: &BTreeMap<String, PathBuf>,
) -> Result<(), Error> {
    for source in sources {
        let folder = cache(root).join(&source.name);
        if !given.contains_key(&source.name) && check(source, &folder).is_err() {
            download(source, &folder)?;
        }
    }
    clones(root, sources, given).map(drop)
}

pub fn cache(root: &Path) -> PathBuf {
    root.join(".cache/upstream")
}

fn check(source: &Source, folder: &Path) -> Result<(), Error> {
    let name = &source.name;
    if !folder.join(".git").exists() {
        let place = folder.display();
        let message = format!("source `{name}`: no clone in {place}, run `parity fetch`");
        return Err(Error::Upstream(message));
    }
    let found = git(folder, &["rev-parse", "HEAD"])?;
    if found.trim() != source.revision {
        return Err(Error::Upstream(format!(
            "source `{name}`: expected revision {}, found {}",
            source.revision,
            found.trim()
        )));
    }
    let packages = source.packages.iter();
    let packages: Vec<String> = packages.map(|package| source.below(package)).collect();
    if let Some(package) = packages
        .iter()
        .find(|package| !folder.join(package).is_dir())
    {
        let message = format!("source `{name}`: the clone has no folder {package}");
        return Err(Error::Upstream(message));
    }
    let mut status = vec!["status", "--porcelain", "--untracked-files=all", "--"];
    status.extend(packages.iter().map(String::as_str));
    let changes = git(folder, &status)?;
    if let Some(first) = changes.lines().next() {
        let count = changes.lines().count();
        return Err(Error::Upstream(format!(
            "source `{name}`: the clone has {count} changed files, the first one is `{}`",
            first.trim()
        )));
    }
    Ok(())
}

/// Clones only the folders of the packages. The clone gets its name at the end, so a stopped download is never taken for a clone.
pub fn download(source: &Source, folder: &Path) -> Result<(), Error> {
    let part = folder.with_added_extension("part");
    for old in [folder, &part] {
        if old.exists() {
            fs::remove_dir_all(old).map_err(Error::file(old))?;
        }
    }
    fs::create_dir_all(&part).map_err(Error::file(&part))?;
    let packages = source.packages.iter();
    let packages: Vec<String> = packages.map(|package| source.below(package)).collect();
    let mut sparse = vec!["sparse-checkout", "set"];
    sparse.extend(packages.iter().map(String::as_str));

    git(&part, &["init", "--quiet"])?;
    git(&part, &["remote", "add", "origin", &source.repository])?;
    git(&part, &sparse)?;
    let fetch = ["fetch", "--quiet", "--depth=1", "--filter=blob:none"];
    git(&part, &[&fetch[..], &["origin", &source.revision]].concat())?;
    git(
        &part,
        &["checkout", "--quiet", "--detach", &source.revision],
    )?;
    fs::rename(&part, folder).map_err(Error::file(folder))
}

pub fn git(folder: &Path, arguments: &[&str]) -> Result<String, Error> {
    let output = Command::new("git")
        // `status` must not write to a clone of the caller.
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .map_err(|error| Error::Upstream(format!("cannot start git: {error}")))?;
    if !output.status.success() {
        return Err(Error::Upstream(format!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
