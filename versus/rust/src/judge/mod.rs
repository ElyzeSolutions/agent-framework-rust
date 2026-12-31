//! Compares what the scenarios give with the saved results of Python, and sorts each difference.
//!
//! `rules.toml` has the differences that this framework wants, with their reasons. The folder `differences` has the exact differences
//! of each scenario that is not the same. So a change of the behavior is always visible, also a small one in a scenario that is
//! different anyway.

mod accepted;
mod pattern;
mod rules;
mod table;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::thread::{available_parallelism, scope};

use serde_json::{Value, to_value};
use versus::{Difference, LoadedScenario, Mode, Runner, Store, differences, normalize, play};

pub use rules::Group;
pub use table::{Row, Table};

use crate::RustRunner;
use rules::Rules;

/// The text of a failure that stops the comparison itself.
type Failed = String;

/// Runs scenarios and judges what they give.
#[derive(Debug)]
pub struct Judge {
    store: Store,
    rules: Rules,
    accepted: PathBuf,
}

/// What a comparison found.
#[derive(Debug, Default)]
pub struct Verdict {
    /// The numbers of each area.
    pub table: Table,
    /// What does not fit to the rules. Empty means that all is good.
    pub faults: Vec<String>,
}

/// One scenario after its run.
struct Played {
    name: String,
    /// The differences that no rule explains, one line for each.
    left: Vec<String>,
    /// The runner cannot play the scenario, with the reason.
    failure: Option<String>,
    /// The rules that explain a difference of this scenario.
    used: BTreeSet<usize>,
}

impl Judge {
    /// Reads the scenarios, the results of Python and the rules from the folder of `versus`.
    ///
    /// # Errors
    ///
    /// The rules cannot be read.
    pub fn open(versus: &Path) -> Result<Self, String> {
        let own = versus.join("rust");
        Ok(Self {
            store: Store::new(versus),
            rules: Rules::read(&own.join("rules.toml"))?,
            accepted: own.join("differences"),
        })
    }

    /// Plays all scenarios with `filter` in their name, and compares them with the rules and the accepted differences.
    ///
    /// # Errors
    ///
    /// A file cannot be read, or no scenario has this name.
    pub fn check(&self, filter: &str) -> Result<Verdict, String> {
        let played = self.play_all(filter)?;
        let mut verdict = Verdict::default();
        for one in &played {
            let accepted = accepted::read(&self.accepted, &one.name)?;
            let entry = self.rules.scenario(&one.name);
            verdict
                .table
                .count(&one.name, entry.map(|entry| entry.group));
            verdict.faults.extend(self.faults_of(one, &accepted));
        }
        if filter.is_empty() {
            verdict.faults.extend(self.unused(&played)?);
        }
        Ok(verdict)
    }

    /// Saves the differences of the scenarios with `filter` in their name as the accepted ones. A person reads the change of the files
    /// before it goes into the repository.
    ///
    /// # Errors
    ///
    /// A file cannot be read or written.
    pub fn accept(&self, filter: &str) -> Result<(), String> {
        for one in self.play_all(filter)? {
            accepted::write(&self.accepted, &one.name, &one.left)?;
        }
        Ok(())
    }

    fn faults_of(&self, one: &Played, accepted: &[String]) -> Vec<String> {
        let name = &one.name;
        let entry = self.rules.scenario(name);
        let missing = entry.filter(|entry| entry.group == Group::Missing);
        match (&one.failure, missing) {
            (Some(reason), Some(entry)) if entry.fails_with.as_ref() == Some(reason) => {
                return Vec::new();
            }
            (Some(reason), _) => return vec![format!("{name}: {reason}")],
            (None, Some(_)) => {
                return vec![format!(
                    "{name}: it is no longer missing, change its entry in rules.toml"
                )];
            }
            (None, None) => {}
        }
        if entry.is_some() && one.left.is_empty() {
            return vec![format!(
                "{name}: it is the same as Python now, remove its entry in rules.toml"
            )];
        }
        let (left, known): (BTreeSet<_>, BTreeSet<_>) =
            (one.left.iter().collect(), accepted.iter().collect());
        let new = left.difference(&known);
        let mut faults: Vec<_> = new.map(|line| format!("{name}: new: {line}")).collect();
        let gone = known.difference(&left);
        faults.extend(gone.map(|line| format!("{name}: gone: {line}")));
        if entry.is_none() && !one.left.is_empty() && faults.is_empty() {
            faults.push(format!("{name}: rules.toml has no reason for it"));
        }
        faults
    }

    /// Rules, entries and files that explain nothing any more.
    fn unused(&self, played: &[Played]) -> Result<Vec<String>, Failed> {
        let used: BTreeSet<usize> = played
            .iter()
            .flat_map(|one| one.used.iter().copied())
            .collect();
        let names: BTreeSet<&str> = played.iter().map(|one| one.name.as_str()).collect();
        let mut faults = self.rules.unused(&used, &names);
        for name in accepted::names(&self.accepted)? {
            if !names.contains(name.as_str()) {
                faults.push(format!("{name}: accepted differences without a scenario"));
            }
        }
        Ok(faults)
    }

    /// Plays the scenarios on all processors, in the order of their names.
    fn play_all(&self, filter: &str) -> Result<Vec<Played>, Failed> {
        let scenarios = self.store.scenarios(filter).map_err(text)?;
        if scenarios.is_empty() {
            return Err(format!("no scenario has {filter:?} in its name"));
        }
        let next = AtomicUsize::new(0);
        let played = Mutex::new(BTreeMap::new());
        // Most of the time a scenario waits, so there can be more of them than processors.
        let threads = available_parallelism().map_or(4, usize::from) * 2;
        scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while let Some(one) = scenarios.get(next.fetch_add(1, Ordering::Relaxed)) {
                        let end = self.play_one(one);
                        let mut played = played.lock().unwrap_or_else(PoisonError::into_inner);
                        played.insert(one.name.clone(), end);
                    }
                });
            }
        });
        let played = played.into_inner().unwrap_or_else(PoisonError::into_inner);
        played.into_values().collect()
    }

    fn play_one(&self, scenario: &LoadedScenario) -> Result<Played, Failed> {
        let expected = self.store.expected(&scenario.name).map_err(text)?;
        let mut played = Played {
            name: scenario.name.clone(),
            left: Vec::new(),
            failure: None,
            used: BTreeSet::new(),
        };
        for mode in &scenario.scenario.modes {
            let actual = match outcome(&mut RustRunner, scenario, *mode) {
                Ok(actual) => actual,
                Err(reason) => {
                    played.failure = Some(reason);
                    break;
                }
            };
            let saved = expected.get(mode.name()).unwrap_or(&Value::Null);
            for difference in differences(saved, &actual) {
                match self.rules.explain(&scenario.name, &difference) {
                    Some(rule) => drop(played.used.insert(rule)),
                    None => played.left.push(line(*mode, &difference)),
                }
            }
        }
        Ok(played)
    }
}

/// The normalized result of one scenario.
///
/// # Errors
///
/// The runner cannot play the scenario. The text is the reason of the runner.
pub fn outcome(
    runner: &mut dyn Runner,
    scenario: &LoadedScenario,
    mode: Mode,
) -> Result<Value, String> {
    let outcome = play(runner, scenario, mode).map_err(|error| match error {
        versus::Error::Runner { reason, .. } => reason,
        other => other.to_string(),
    })?;
    Ok(normalize(&to_value(outcome).map_err(text)?))
}

/// A difference in one line. A long value is cut there, so a checksum of the complete values stands behind it.
fn line(mode: Mode, difference: &Difference) -> String {
    /// `Display` cuts a value above this length.
    const SHOWN: usize = 160;
    let values = [&difference.expected, &difference.actual];
    let texts = values.map(|value| value.as_ref().map_or_else(String::new, Value::to_string));
    let line = format!("{}{difference}", mode.name());
    if texts.iter().all(|text| text.chars().count() <= SHOWN) {
        return line;
    }
    format!("{line} #{:016x}", checksum(&texts.join("\n")))
}

/// FNV-1a. It is the same on each machine and in each version of Rust.
fn checksum(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |sum, byte| {
        (sum ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
