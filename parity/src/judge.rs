//! Decides the state of each test of Microsoft, and finds what is wrong in our files.

mod dotnet;
mod python;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use crate::catalog::{self, Catalog, Listed};
use crate::error::Error;
use crate::results::Outcome;
use crate::rust_tests::{self, Runs, RustTest};
use crate::sources::Language;
use crate::{names, sources};

/// What we did with a test of Microsoft.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// Its file is not a part of version 1.
    OutOfScope,
    /// It has a written reason why it does not apply.
    Excluded,
    /// Only for .NET: a Python test has the same behavior.
    Same,
    /// A Rust test exists.
    Written,
    /// A Rust test exists, but a condition such as `#[cfg(...)]` can stop it. Only saved results prove that it runs.
    Conditional,
    /// A Rust test exists, but `#[ignore]` stops it. It proves nothing, so it counts as open.
    Ignored,
    /// Only in the report: `#[ignore]` or a condition stops the test, but saved results show that somebody ran it and it passed.
    ByHand,
    /// There is no Rust test yet.
    Open,
    /// Only for .NET: nobody decided yet what to do with it.
    Unanswered,
}

pub struct Case {
    pub test: Listed,
    pub state: State,
}

/// The tests of one package.
pub struct Package {
    pub language: Language,
    pub name: String,
    pub cases: Vec<Case>,
}

pub struct Judgement {
    pub packages: Vec<Package>,
    pub problems: Vec<String>,
}

impl Judgement {
    /// Gives saved results the names without topic modules. A failure counts more than a success.
    pub fn name_results(&self, results: BTreeMap<String, Outcome>) -> BTreeMap<String, Outcome> {
        let cases = self.packages.iter().flat_map(|package| &package.cases);
        let known: BTreeSet<&str> = cases.map(|case| case.test.rust.as_str()).collect();
        let mut named = BTreeMap::new();
        for (name, outcome) in results {
            let short = if known.contains(name.as_str()) {
                None
            } else {
                names::without_topics(&name, &known)
            };
            let kept = named.entry(short.unwrap_or(name)).or_insert(outcome);
            *kept = outcome.max(*kept);
        }
        named
    }
}

type RustTests = BTreeMap<String, RustTest>;

/// Compares the catalogs, our answers and our Rust tests.
pub fn judge(root: &Path) -> Result<Judgement, Error> {
    let parity = root.join("parity");
    let sources = sources::read(&parity)?;
    let catalogs = catalog::read(&parity, &sources)?;
    let rust = rust_tests::find(root, &targets(&catalogs))?;

    let mut problems = rust.problems;
    let tests = without_topics(rust.tests, &known(&catalogs), &mut problems);
    let is_python = |catalog: &Catalog| catalog.language == Language::Python;
    let (python, dotnet) = catalogs.into_iter().partition(is_python);
    let mut packages = python::judge(&parity, python, &tests, &mut problems)?;
    let answers = dotnet::judge(&parity, dotnet, &packages, &tests, &mut problems)?;
    packages.extend(answers);
    problems.extend(same_names(&packages));
    problems.extend(misplaced(&packages, &tests));
    Ok(Judgement { packages, problems })
}

fn targets(catalogs: &[Catalog]) -> BTreeSet<String> {
    let target = |catalog: &Catalog| match catalog.language {
        Language::Python => names::target(&catalog.package),
        Language::Dotnet => names::DOTNET.to_owned(),
    };
    catalogs.iter().map(target).collect()
}

fn known(catalogs: &[Catalog]) -> BTreeSet<&str> {
    let tests = catalogs.iter().flat_map(|catalog| &catalog.tests);
    tests.map(|test| test.rust.as_str()).collect()
}

/// Gives each test its name without topic modules.
fn without_topics(
    found: RustTests,
    known: &BTreeSet<&str>,
    problems: &mut Vec<String>,
) -> RustTests {
    let mut tests = RustTests::new();
    for (name, test) in found {
        let short = if known.contains(name.as_str()) {
            None
        } else {
            names::without_topics(&name, known)
        };
        let short = short.unwrap_or(name);
        if let Some(other) = tests.get(&short) {
            let files = [other.files.join(", "), test.files.join(", ")];
            problems.push(format!(
                "`{short}` is written twice: {}",
                files.join(" and ")
            ));
            continue;
        }
        tests.insert(short, test);
    }
    tests
}

/// One Rust test cannot stand for two tests of Microsoft. A test that needs no Rust test does not matter.
fn same_names(packages: &[Package]) -> Vec<String> {
    let mut owners: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for package in packages {
        for case in &package.cases {
            use State::{Conditional, Ignored, Open, Written};
            if matches!(case.state, Written | Conditional | Ignored | Open) {
                let owner = format!("{}/{}", package.name, case.test.id);
                owners.entry(&case.test.rust).or_default().push(owner);
            }
        }
    }
    let shared = owners.into_iter().filter(|(_, owners)| owners.len() > 1);
    let problem = |(name, owners): (&str, Vec<String>)| {
        format!("`{name}` is the Rust name of {}", owners.join(" and "))
    };
    shared.map(problem).collect()
}

/// The state of a test that needs a Rust test.
fn wanted(test: &Listed, rust: &RustTests) -> State {
    match rust.get(&test.rust).map(|found| found.runs) {
        Some(Runs::Always) => State::Written,
        Some(Runs::Perhaps) => State::Conditional,
        Some(Runs::Never) => State::Ignored,
        None => State::Open,
    }
}

/// Rust tests that no test of Microsoft asks for.
fn misplaced(packages: &[Package], rust: &RustTests) -> Vec<String> {
    let cases = packages.iter().flat_map(|package| &package.cases);
    let states: BTreeMap<&str, State> = cases
        .map(|case| (case.test.rust.as_str(), case.state))
        .collect();
    let mut problems = Vec::new();
    for (name, test) in rust {
        let why = match states.get(name.as_str()) {
            Some(
                State::Written | State::Conditional | State::Ignored | State::ByHand | State::Open,
            ) => continue,
            None => "matches no test of Microsoft, move it to another test target",
            Some(State::Excluded) => "is written, but a file says that it does not apply",
            Some(State::OutOfScope) => "is written, but scope.toml puts its file outside",
            Some(State::Same) => "is written, but the .NET answer names a Python test",
            Some(State::Unanswered) => {
                "is written, but the .NET answer is missing, add it to `new`"
            }
        };
        problems.push(format!("{}: `{name}` {why}", test.files.join(", ")));
    }
    problems
}
