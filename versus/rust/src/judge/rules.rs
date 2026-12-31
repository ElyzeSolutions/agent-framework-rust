//! `rules.toml`: the wanted differences and the scenarios that are not the same.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use serde::Deserialize;
use versus::Difference;

use super::pattern::{Pattern, glob, is_place};

/// Why a scenario is not the same as in Python.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    /// This framework does it in another way on purpose. `docs/differences.md` has the reason.
    Wanted,
    /// A mistake of this framework that somebody has to correct.
    Defect,
    /// A feature that this framework does not have yet.
    Missing,
}

/// The file `rules.toml`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Rules {
    rule: Vec<Rule>,
    scenario: Vec<Entry>,
}

/// A wanted difference at a place that many scenarios have.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    /// The scenarios. Without them the rule is for all.
    #[serde(default)]
    scenarios: Vec<String>,
    paths: Vec<String>,
    python: Pattern,
    rust: Pattern,
    reason: String,
}

/// Scenarios with differences of their own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    names: Vec<String>,
    pub(super) group: Group,
    /// What the runner says when a feature is missing.
    pub(super) fails_with: Option<String>,
    reason: String,
}

impl Rules {
    pub(super) fn read(path: &Path) -> Result<Self, String> {
        let failed = |error: &dyn std::fmt::Display| format!("{}: {error}", path.display());
        let text = fs::read_to_string(path).map_err(|error| failed(&error))?;
        let rules: Self = toml::from_str(&text).map_err(|error| failed(&error))?;
        rules.check().map_err(|error| failed(&error))?;
        Ok(rules)
    }

    fn check(&self) -> Result<(), String> {
        let reasons = self.rule.iter().map(|rule| &rule.reason);
        let mut reasons = reasons.chain(self.scenario.iter().map(|entry| &entry.reason));
        if reasons.any(|reason| reason.trim().is_empty()) {
            return Err("a reason is empty".to_owned());
        }
        let mut known = BTreeSet::new();
        let mut names = self.scenario.iter().flat_map(|entry| &entry.names);
        match names.find(|name| !known.insert(name.as_str())) {
            Some(name) => Err(format!("{name} is there two times")),
            None => Ok(()),
        }
    }

    pub(super) fn scenario(&self, name: &str) -> Option<&Entry> {
        let mut entries = self.scenario.iter();
        entries.find(|entry| entry.names.iter().any(|one| one == name))
    }

    /// The number of the rule that explains the difference.
    pub(super) fn explain(&self, scenario: &str, difference: &Difference) -> Option<usize> {
        self.rule.iter().position(|rule| {
            (rule.scenarios.is_empty() || rule.scenarios.iter().any(|one| glob(one, scenario, "")))
                && rule
                    .paths
                    .iter()
                    .any(|path| is_place(path, &difference.path))
                && rule.python.fits(difference.expected.as_ref())
                && rule.rust.fits(difference.actual.as_ref())
        })
    }

    /// The rules and the entries that no scenario needs.
    pub(super) fn unused(&self, used: &BTreeSet<usize>, names: &BTreeSet<&str>) -> Vec<String> {
        let rules = self.rule.iter().enumerate();
        let rules = rules.filter(|(number, _)| !used.contains(number));
        let rules = rules.map(|(_, rule)| format!("no scenario needs the rule {:?}", rule.paths));
        let entries = self.scenario.iter().flat_map(|entry| &entry.names);
        let entries = entries.filter(|name| !names.contains(name.as_str()));
        let entries = entries.map(|name| format!("{name}: an entry without a scenario"));
        rules.chain(entries).collect()
    }
}
