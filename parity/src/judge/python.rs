//! `scope.toml` and the files in `exclusions/python/`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use super::{Case, Package, RustTests, State, wanted};
use crate::catalog::{Catalog, Listed};
use crate::error::Error;
use crate::files;

/// The files of a package that belong to version 1, and those that do not.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    #[serde(default, rename = "in")]
    inside: Vec<String>,
    #[serde(default, rename = "out")]
    outside: Vec<Outside>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outside {
    reason: String,
    files: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExclusionFile {
    #[serde(default)]
    exclude: Vec<Exclusion>,
}

/// Tests that have no meaning in Rust: `core/tests/core/test_types.py::TestX::test_y`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Exclusion {
    reason: String,
    tests: Vec<String>,
}

pub fn judge(
    parity: &Path,
    catalogs: Vec<Catalog>,
    rust: &RustTests,
    problems: &mut Vec<String>,
) -> Result<Vec<Package>, Error> {
    let mut scopes: BTreeMap<String, Scope> = files::read_toml(&parity.join("scope.toml"))?;
    let mut excluded = exclusions(parity, problems)?;
    let mut packages = Vec::new();
    for catalog in catalogs {
        let package = catalog.package;
        let known: BTreeSet<&str> = catalog.tests.iter().map(Listed::file).collect();
        let scope = scopes.remove(&package).unwrap_or_default();
        let outside = outside(&package, &scope, &known, problems);
        let cases = catalog.tests.into_iter().map(|test| {
            let id = format!("{package}/{}", test.id);
            let reason = excluded.remove(&id);
            let state = if outside.contains(test.file()) {
                if let Some(file) = reason {
                    problems.push(format!("{file}: `{id}` is already out of scope"));
                }
                State::OutOfScope
            } else if reason.is_some() {
                State::Excluded
            } else {
                wanted(&test, rust)
            };
            Case { test, state }
        });
        packages.push(Package {
            language: catalog.language,
            cases: cases.collect(),
            name: package,
        });
    }
    for package in scopes.keys() {
        problems.push(format!("scope.toml: package `{package}` has no catalog"));
    }
    for (id, file) in excluded {
        problems.push(format!("{file}: `{id}` is not a test of Microsoft"));
    }
    Ok(packages)
}

/// Returns the files outside, and reports each file that is not listed exactly once.
fn outside(
    package: &str,
    scope: &Scope,
    known: &BTreeSet<&str>,
    problems: &mut Vec<String>,
) -> BTreeSet<String> {
    let mut listed = BTreeSet::new();
    let outside = scope.outside.iter().flat_map(|group| &group.files);
    for file in scope.inside.iter().chain(outside.clone()) {
        if !listed.insert(file.as_str()) {
            problems.push(format!("scope.toml: `{package}/{file}` is there twice"));
        }
        if !known.contains(file.as_str()) {
            problems.push(format!("scope.toml: `{package}/{file}` has no tests"));
        }
    }
    for file in known.difference(&listed) {
        problems.push(format!("scope.toml: `{package}/{file}` is missing"));
    }
    if scope.outside.iter().any(|group| is_blank(&group.reason)) {
        problems.push(format!("scope.toml: a group of `{package}` has no reason"));
    }
    outside.cloned().collect()
}

/// Returns the file that excludes each test.
fn exclusions(
    parity: &Path,
    problems: &mut Vec<String>,
) -> Result<BTreeMap<String, String>, Error> {
    let folder = parity.join("exclusions/python");
    let mut excluded = BTreeMap::new();
    for file in files::below(&folder, "toml")? {
        let groups: ExclusionFile = files::read_toml(&folder.join(&file))?;
        let file = format!("exclusions/python/{file}");
        for group in groups.exclude {
            if is_blank(&group.reason) {
                problems.push(format!("{file}: an exclusion has no reason"));
            }
            for test in group.tests {
                if let Some(first) = excluded.insert(test.clone(), file.clone()) {
                    problems.push(format!("{file}: `{test}` is already in {first}"));
                }
            }
        }
    }
    Ok(excluded)
}

pub fn is_blank(reason: &str) -> bool {
    reason.trim().is_empty()
}
