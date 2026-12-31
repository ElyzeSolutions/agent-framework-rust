//! Counts the tests for each file, package and language.

use std::collections::BTreeMap;
use std::iter::Sum;
use std::ops::Add;

use serde::Serialize;

use crate::judge::{Case, Judgement, Package, State};
use crate::results::Outcome;
use crate::sources::Language;

#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Counts {
    pub total: usize,
    pub out_of_scope: usize,
    pub excluded: usize,
    /// .NET tests with the behavior of a Python test.
    pub same: usize,
    pub written: usize,
    /// A condition can stop the Rust test, and no saved result shows that it ran.
    pub conditional: usize,
    /// Includes the Rust tests with `#[ignore]`.
    pub open: usize,
    pub unanswered: usize,
    /// The last three are only there with saved results. They divide the written tests.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub did_not_run: Option<usize>,
}

#[derive(Serialize)]
pub struct Report {
    /// What is wrong in our files. The numbers are not reliable while there is a problem.
    pub problems: Vec<String>,
    pub python: Section,
    pub dotnet: Section,
}

/// One language.
#[derive(Default, Serialize)]
pub struct Section {
    pub counts: Counts,
    pub packages: Vec<PackageReport>,
}

#[derive(Serialize)]
pub struct PackageReport {
    pub package: String,
    pub counts: Counts,
    pub files: Vec<FileReport>,
}

#[derive(Serialize)]
pub struct FileReport {
    pub file: String,
    pub counts: Counts,
    /// The tests of Microsoft that still need work.
    pub open: Vec<String>,
    pub conditional: Vec<String>,
    pub failed: Vec<String>,
    pub did_not_run: Vec<String>,
}

type Results = BTreeMap<String, Outcome>;

impl Report {
    pub fn new(judgement: Judgement, results: Option<&Results>) -> Self {
        let Judgement { packages, problems } = judgement;
        let section = |language| {
            let packages = packages
                .iter()
                .filter(|package| package.language == language)
                .map(|package| PackageReport::new(package, results));
            let packages: Vec<PackageReport> = packages.collect();
            Section {
                counts: packages.iter().map(|package| package.counts).sum(),
                packages,
            }
        };
        Self {
            problems,
            python: section(Language::Python),
            dotnet: section(Language::Dotnet),
        }
    }

    pub fn packages(&self) -> impl Iterator<Item = &PackageReport> {
        self.python.packages.iter().chain(&self.dotnet.packages)
    }

    pub fn missing(&self) -> usize {
        self.python.counts.missing() + self.dotnet.counts.missing()
    }
}

impl PackageReport {
    fn new(package: &Package, results: Option<&Results>) -> Self {
        let files = package
            .cases
            .chunk_by(|left, right| left.test.file() == right.test.file())
            .map(|cases| FileReport::new(cases, results));
        let files: Vec<FileReport> = files.collect();
        Self {
            package: package.name.clone(),
            counts: files.iter().map(|file| file.counts).sum(),
            files,
        }
    }
}

impl FileReport {
    fn new(cases: &[Case], results: Option<&Results>) -> Self {
        let outcome = |case: &Case| results?.get(&case.test.rust).copied();
        // A result proves that the condition was true, or that somebody ran the ignored test with what it needs.
        let state = |case: &Case| match case.state {
            State::Conditional | State::Ignored if outcome(case).is_some() => State::Written,
            state => state,
        };
        let ids = |wanted: &dyn Fn(&Case) -> bool| -> Vec<String> {
            let wanted = cases.iter().filter(|case| wanted(case));
            wanted.map(|case| case.test.id.clone()).collect()
        };
        let count = |wanted: State| cases.iter().filter(|case| state(case) == wanted).count();
        let ended = |wanted: Option<Outcome>| {
            ids(&|case| {
                results.is_some() && state(case) == State::Written && outcome(case) == wanted
            })
        };
        let passed = ended(Some(Outcome::Passed)).len();
        let failed = ended(Some(Outcome::Failed));
        let did_not_run = ended(None);
        let open = [State::Open, State::Ignored, State::Unanswered];
        Self {
            file: cases.first().map_or("", |case| case.test.file()).to_owned(),
            counts: Counts {
                total: cases.len(),
                out_of_scope: count(State::OutOfScope),
                excluded: count(State::Excluded),
                same: count(State::Same),
                written: count(State::Written),
                conditional: count(State::Conditional),
                open: count(State::Open) + count(State::Ignored),
                unanswered: count(State::Unanswered),
                passed: results.map(|_| passed),
                failed: results.map(|_| failed.len()),
                did_not_run: results.map(|_| did_not_run.len()),
            },
            open: ids(&|case| open.contains(&state(case))),
            conditional: ids(&|case| state(case) == State::Conditional),
            failed,
            did_not_run,
        }
    }
}

impl Counts {
    /// The tests that stop version 1.
    pub fn missing(&self) -> usize {
        let not_passed = self.failed.unwrap_or(0) + self.did_not_run.unwrap_or(0);
        self.open + self.unanswered + self.conditional + not_passed
    }
}

impl Add for Counts {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        let sum = |left: Option<usize>, right: Option<usize>| match (left, right) {
            (None, None) => None,
            _ => Some(left.unwrap_or(0) + right.unwrap_or(0)),
        };
        Self {
            total: self.total + other.total,
            out_of_scope: self.out_of_scope + other.out_of_scope,
            excluded: self.excluded + other.excluded,
            same: self.same + other.same,
            written: self.written + other.written,
            conditional: self.conditional + other.conditional,
            open: self.open + other.open,
            unanswered: self.unanswered + other.unanswered,
            passed: sum(self.passed, other.passed),
            failed: sum(self.failed, other.failed),
            did_not_run: sum(self.did_not_run, other.did_not_run),
        }
    }
}

impl Sum for Counts {
    fn sum<I: Iterator<Item = Self>>(counts: I) -> Self {
        counts.fold(Self::default(), Add::add)
    }
}
