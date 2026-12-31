//! What the checks found.

use std::collections::BTreeSet;
use std::fmt;

/// How one check ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The store does it.
    Passed,
    /// The store does something else.
    Failed(String),
    /// Nobody tested it, for this reason.
    Skipped(String),
}

/// What the checks found.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Report {
    /// Each check with its end.
    pub outcomes: Vec<(String, Outcome)>,
    /// What the store refused with `Unsupported`, for example an operator. It is no mistake, but the store should say it in its documentation.
    pub notes: BTreeSet<String>,
}

impl Report {
    pub(super) fn add(&mut self, check: &str, outcome: Outcome) {
        self.outcomes.push((check.to_owned(), outcome));
    }

    /// The checks that failed, with the reason.
    pub fn failures(&self) -> impl Iterator<Item = (&str, &str)> {
        self.outcomes
            .iter()
            .filter_map(|(name, outcome)| match outcome {
                Outcome::Failed(text) => Some((name.as_str(), text.as_str())),
                _ => None,
            })
    }

    /// Ends the test when a check failed.
    ///
    /// # Panics
    ///
    /// A check failed. The text has the whole report.
    pub fn assert(&self) {
        let passed = self.failures().next().is_none();
        assert!(passed, "The store does not follow the contract.\n{self}");
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, outcome) in &self.outcomes {
            match outcome {
                Outcome::Passed => writeln!(f, "ok      {name}")?,
                Outcome::Failed(text) => writeln!(f, "FAILED  {name}: {text}")?,
                Outcome::Skipped(text) => writeln!(f, "skipped {name}: {text}")?,
            }
        }
        for note in &self.notes {
            writeln!(f, "note    {note}")?;
        }
        Ok(())
    }
}
