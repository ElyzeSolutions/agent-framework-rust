//! Reads the tests in the sources of Microsoft. It does not run any of their code.

mod csharp;
mod csharp_tokens;
mod cursor;
mod python;
mod python_lines;

use std::collections::BTreeSet;
use std::path::Path;

use crate::error::Error;
use crate::files;
use crate::sources::{Language, Source};

/// What a reader finds in one file.
#[derive(Default)]
struct Found {
    /// `TestX::test_y`
    tests: Vec<String>,
    doubts: Vec<Doubt>,
}

/// Something that can be a test, or can hold tests. The reader cannot tell.
struct Doubt {
    name: String,
    reason: String,
}

/// The tests of one package, and what the reader could not decide.
pub struct Read {
    /// `tests/core/test_types.py::TestX::test_y`
    pub tests: Vec<String>,
    pub problems: Vec<String>,
}

/// Lists the tests of one package.
///
/// Nothing is lost without a message. A doubt is an error until `not_tests` in `sources.toml` decides it.
pub fn tests(source: &Source, clone: &Path, package: &str) -> Result<Vec<String>, Error> {
    let mut read = read(source, clone, package)?;
    if read.tests.is_empty() {
        let folder = clone.join(source.below(package));
        let problem = format!("no tests found in {}", folder.display());
        read.problems.push(problem);
    }
    if read.problems.is_empty() {
        Ok(read.tests)
    } else {
        Err(Error::Upstream(read.problems.join("\n")))
    }
}

/// Reads the tests of one package and keeps going at a doubt.
pub fn read(source: &Source, clone: &Path, package: &str) -> Result<Read, Error> {
    let folder = clone.join(source.below(package));
    let extension = match source.language {
        Language::Python => "py",
        Language::Dotnet => "cs",
    };
    let mut decided = Decided::new(source, package);
    let mut problems = Vec::new();
    let mut tests = Vec::new();
    for file in files::below(&folder, extension)? {
        if source.language == Language::Python && !is_pytest_file(&file) {
            continue;
        }
        let text = files::read(&folder.join(&file))?;
        let found = match source.language {
            Language::Python => python::tests(&text),
            Language::Dotnet => csharp::tests(&text),
        };
        let names = found.tests.iter().map(|name| format!("{file}::{name}"));
        tests.extend(names.filter(|id| !decided.covers(id)));
        for Doubt { name, reason } in found.doubts {
            let id = format!("{file}::{name}");
            if !decided.covers(&id) {
                problems.push(format!(
                    "cannot tell if `{package}/{id}` is a test: {reason}"
                ));
            }
        }
    }
    let unused = decided.names.difference(&decided.used);
    problems.extend(unused.map(|id| format!("not_tests: there is no `{package}/{id}`")));
    Ok(Read { tests, problems })
}

/// The entries of `not_tests` for one package.
struct Decided<'a> {
    names: BTreeSet<&'a str>,
    used: BTreeSet<&'a str>,
}

impl<'a> Decided<'a> {
    fn new(source: &'a Source, package: &str) -> Self {
        let names = source.not_tests.iter().flat_map(|group| &group.names);
        let below = |name: &'a String| name.strip_prefix(package)?.strip_prefix('/');
        Self {
            names: names.filter_map(below).collect(),
            used: BTreeSet::new(),
        }
    }

    /// An entry stands for a test, or for a class with all that is in it.
    fn covers(&mut self, id: &str) -> bool {
        let is_in = |entry: &str| {
            id.strip_prefix(entry)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with("::"))
        };
        let entry = self.names.iter().copied().find(|entry| is_in(entry));
        self.used.extend(entry);
        entry.is_some()
    }
}

/// The file names that pytest collects.
fn is_pytest_file(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    file.starts_with("tests/") && (name.starts_with("test_") || name.ends_with("_test.py"))
}
