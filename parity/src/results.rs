//! Reads the saved output of `cargo test --no-fail-fast`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::Error;
use crate::files;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Outcome {
    Passed,
    /// Worse than `Passed`: when two crates have the same test, one failure counts.
    Failed,
}

/// The tests that ran, by name: `core::test_types::test_x::test_y`.
pub type Results = BTreeMap<String, Outcome>;

/// What shows that a test ran.
pub struct Evidence {
    /// The results of this run.
    pub results: Option<Results>,
    /// The newest result in `parity/results` for each test, with its date.
    pub saved: BTreeMap<String, (String, Outcome)>,
}

impl Evidence {
    /// `names` gives the results the names that the report uses.
    pub fn read(
        results: Option<&Path>,
        saved: &Path,
        names: impl Fn(Results) -> Results,
    ) -> Result<Self, Error> {
        let mut newest = BTreeMap::new();
        // The names are dates and sorted, so a newer result replaces an older one.
        for file in files::below(saved, "txt")? {
            let path = saved.join(&file);
            let date = file.strip_suffix(".txt").unwrap_or(&file);
            if !is_date(date) {
                return Err(Error::Results(format!(
                    "{}: the name must be a date such as 2026-12-31.txt",
                    path.display()
                )));
            }
            for (name, outcome) in names(read(&path)?) {
                newest.insert(name, (date.to_owned(), outcome));
            }
        }
        Ok(Self {
            results: results.map(read).transpose()?.map(names),
            saved: newest,
        })
    }
}

fn is_date(text: &str) -> bool {
    let shape = "0000-00-00";
    let same = |(found, wanted): (char, char)| match wanted {
        '0' => found.is_ascii_digit(),
        _ => found == wanted,
    };
    text.len() == shape.len() && text.chars().zip(shape.chars()).all(same)
}

fn read(path: &Path) -> Result<Results, Error> {
    let text = without_colors(&files::read(path)?);
    let mut target = None;
    let mut has_targets = false;
    let mut outcomes = BTreeMap::new();
    for line in text.lines().map(str::trim) {
        if let Some(binary) = line.strip_prefix("Running ") {
            has_targets = true;
            target = target_of(binary);
        } else if line.starts_with("Doc-tests ") {
            target = None;
        } else if let (Some(target), Some((name, outcome))) = (target.as_deref(), result(line)) {
            let kept = outcomes
                .entry(format!("{target}::{name}"))
                .or_insert(outcome);
            *kept = outcome.max(*kept);
        }
    }
    if has_targets {
        Ok(outcomes)
    } else {
        Err(Error::Results(format!(
            "{}: no `Running` line, save both outputs: cargo test --no-fail-fast > results.txt 2>&1",
            path.display()
        )))
    }
}

/// `tests/core/main.rs (target/debug/deps/core-1a2b)` is the target `core`. Unit tests have none.
fn target_of(binary: &str) -> Option<String> {
    let path = binary.split(" (").next()?.replace('\\', "/");
    let (_, below) = path.rsplit_once("tests/")?;
    let target = below
        .strip_suffix("/main.rs")
        .or(below.strip_suffix(".rs"))?;
    Some(target.to_owned())
}

/// Reads `test a::b ... ok` and `test a::b - should panic ... FAILED`. An ignored test did not run.
fn result(line: &str) -> Option<(&str, Outcome)> {
    let (name, end) = line.strip_prefix("test ")?.rsplit_once(" ... ")?;
    let name = name.strip_suffix(" - should panic").unwrap_or(name);
    let outcome = match end.split_whitespace().next()? {
        "ok" => Outcome::Passed,
        "FAILED" => Outcome::Failed,
        _ => return None,
    };
    Some((name, outcome))
}

fn without_colors(text: &str) -> String {
    let mut plain = String::new();
    let mut parts = text.split("\u{1b}[");
    plain.extend(parts.next());
    for part in parts {
        plain.extend(part.split_once('m').map(|(_, rest)| rest));
    }
    plain
}
