//! Counts the tests for each file, package and language.

use std::collections::BTreeMap;
use std::iter::Sum;
use std::ops::Add;

use serde::Serialize;

use crate::judge::{Case, Package, State};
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
    /// Includes the Rust tests with `#[ignore]`.
    pub open: usize,
    pub unanswered: usize,
    /// Only with saved results. Written tests that are in neither number did not run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub passed: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<usize>,
}

#[derive(Serialize)]
pub struct Report {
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
    pub failed: Vec<String>,
}

type Results = BTreeMap<String, Outcome>;

impl Report {
    pub fn new(packages: &[Package], results: Option<&Results>) -> Self {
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
        let count = |states: &[State]| {
            let wanted = cases.iter().filter(|case| states.contains(&case.state));
            wanted.count()
        };
        let ids = |wanted: &dyn Fn(&Case) -> bool| -> Vec<String> {
            let wanted = cases.iter().filter(|case| wanted(case));
            wanted.map(|case| case.test.id.clone()).collect()
        };
        let ended = |case: &Case, wanted: Outcome| {
            let outcome = results.and_then(|results| results.get(&case.test.rust));
            case.state == State::Written && outcome == Some(&wanted)
        };
        let failed = ids(&|case| ended(case, Outcome::Failed));
        let passed = ids(&|case| ended(case, Outcome::Passed)).len();
        let open = [State::Open, State::Ignored];
        Self {
            file: cases.first().map_or("", |case| case.test.file()).to_owned(),
            counts: Counts {
                total: cases.len(),
                out_of_scope: count(&[State::OutOfScope]),
                excluded: count(&[State::Excluded]),
                same: count(&[State::Same]),
                written: count(&[State::Written]),
                open: count(&open),
                unanswered: count(&[State::Unanswered]),
                passed: results.map(|_| passed),
                failed: results.map(|_| failed.len()),
            },
            open: ids(&|case| open.contains(&case.state) || case.state == State::Unanswered),
            failed,
        }
    }
}

impl Counts {
    /// The tests that stop version 1: open, without an answer, failed, or not in the saved results.
    pub fn missing(&self) -> usize {
        let proven = self.passed.unwrap_or(self.written);
        self.open + self.unanswered + self.written.saturating_sub(proven)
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
            open: self.open + other.open,
            unanswered: self.unanswered + other.unanswered,
            passed: sum(self.passed, other.passed),
            failed: sum(self.failed, other.failed),
        }
    }
}

impl Sum for Counts {
    fn sum<I: Iterator<Item = Self>>(counts: I) -> Self {
        counts.fold(Self::default(), Add::add)
    }
}
