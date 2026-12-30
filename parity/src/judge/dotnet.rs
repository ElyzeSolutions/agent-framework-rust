//! The files in `dotnet/`: each .NET test gets one of three answers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Deserialize;

use super::python::is_blank;
use super::{Case, Package, RustTests, State, wanted};
use crate::catalog::Catalog;
use crate::error::Error;
use crate::files;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Answers {
    /// Behavior that only .NET covers. A Rust test in the target `dotnet` proves it.
    #[serde(default)]
    new: Vec<String>,
    /// The Python test with the same behavior: `"X.cs::X::Y" = "core/tests/core/test_x.py::test_y"`.
    #[serde(default)]
    same: BTreeMap<String, String>,
    #[serde(default)]
    skip: Vec<Skip>,
}

/// Tests that do not apply.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Skip {
    reason: String,
    #[serde(default)]
    tests: Vec<String>,
    /// All tests of these files.
    #[serde(default)]
    files: Vec<String>,
}

#[derive(Clone, Copy)]
enum Answer {
    New,
    Same,
    Skip,
}

pub fn judge(
    parity: &Path,
    catalogs: Vec<Catalog>,
    python: &[Package],
    rust: &RustTests,
    problems: &mut Vec<String>,
) -> Result<Vec<Package>, Error> {
    let folder = parity.join("dotnet");
    let mut unknown: BTreeSet<String> = files::below(&folder, "toml")?.into_iter().collect();
    let python = states(python);
    let mut packages = Vec::new();
    for catalog in catalogs {
        let file = format!("{}.toml", catalog.package);
        let answers = if unknown.remove(&file) {
            files::read_toml(&folder.join(&file))?
        } else {
            Answers::default()
        };
        let mut report = |problem: String| problems.push(format!("dotnet/{file}: {problem}"));
        check_python(&answers, &python, &mut report);
        let answers = by_test(answers, &catalog, &mut report);
        let cases = catalog.tests.into_iter().map(|test| {
            let state = match answers.get(&test.id) {
                Some(Answer::New) => wanted(&test, rust),
                Some(Answer::Same) => State::Same,
                Some(Answer::Skip) => State::Excluded,
                None => State::Unanswered,
            };
            Case { test, state }
        });
        packages.push(Package {
            language: catalog.language,
            cases: cases.collect(),
            name: catalog.package,
        });
    }
    for file in unknown {
        problems.push(format!("dotnet/{file}: this project has no catalog"));
    }
    Ok(packages)
}

fn states(packages: &[Package]) -> BTreeMap<String, State> {
    let mut states = BTreeMap::new();
    for package in packages {
        for case in &package.cases {
            states.insert(format!("{}/{}", package.name, case.test.id), case.state);
        }
    }
    states
}

/// A Python test that we do not port covers nothing.
fn check_python(
    answers: &Answers,
    python: &BTreeMap<String, State>,
    report: &mut impl FnMut(String),
) {
    for test in answers.same.values() {
        match python.get(test) {
            None => report(format!("`{test}` is not a Python test of Microsoft")),
            Some(State::OutOfScope | State::Excluded) => {
                report(format!("`{test}` has no Rust test, choose another answer"));
            }
            Some(_) => {}
        }
    }
}

fn by_test(
    answers: Answers,
    catalog: &Catalog,
    report: &mut impl FnMut(String),
) -> BTreeMap<String, Answer> {
    let mut given: Vec<(String, Answer)> = Vec::new();
    given.extend(answers.new.into_iter().map(|test| (test, Answer::New)));
    given.extend(answers.same.into_keys().map(|test| (test, Answer::Same)));
    for skip in answers.skip {
        if is_blank(&skip.reason) {
            report("a `skip` has no reason".to_owned());
        }
        given.extend(skip.tests.into_iter().map(|test| (test, Answer::Skip)));
        for file in skip.files {
            let tests = catalog.tests.iter().filter(|test| test.file() == file);
            let tests: Vec<_> = tests.map(|test| (test.id.clone(), Answer::Skip)).collect();
            if tests.is_empty() {
                report(format!("`{file}` has no tests"));
            }
            given.extend(tests);
        }
    }
    let known: BTreeSet<&str> = catalog.tests.iter().map(|test| test.id.as_str()).collect();
    let mut found = BTreeMap::new();
    for (test, answer) in given {
        if !known.contains(test.as_str()) {
            report(format!("`{test}` is not a test of Microsoft"));
        } else if found.insert(test.clone(), answer).is_some() {
            report(format!("`{test}` has two answers"));
        }
    }
    found
}
