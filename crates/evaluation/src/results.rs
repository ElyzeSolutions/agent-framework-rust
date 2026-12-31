//! What an evaluator says about all items.

use std::collections::BTreeMap;

use crate::gate::{few, walk};
use crate::{EvalItemResult, EvalNotPassed, Gate, RunStatus};

/// How many items or scores passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub struct ResultCounts {
    /// They are good.
    pub passed: u64,
    /// They are not good.
    pub failed: u64,
    /// Nobody knows: the evaluation itself failed.
    pub errored: u64,
}

impl ResultCounts {
    /// These numbers, and no errors.
    #[must_use]
    pub fn new(passed: u64, failed: u64) -> Self {
        Self {
            passed,
            failed,
            errored: 0,
        }
    }

    /// Counts one more.
    pub fn add(&mut self, passed: bool) {
        if passed {
            self.passed += 1;
        } else {
            self.failed += 1;
        }
    }

    fn all_passed(self) -> bool {
        self.failed == 0 && self.errored == 0 && self.passed > 0
    }
}

/// The results of one evaluator.
///
/// ```
/// # use agent_framework_evaluation::{EvalNotPassed, EvalResults, Gate};
/// # fn show(results: &EvalResults) -> Result<(), EvalNotPassed> {
/// results.ensure_passed()?;
/// results.ensure(&Gate::score(0.8).evaluator("relevance"))?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EvalResults {
    /// The name of the evaluator.
    pub provider: String,
    /// The id of the definition at the provider.
    pub eval_id: String,
    /// The id of the run at the provider.
    pub run_id: String,
    /// How the run ended.
    pub status: RunStatus,
    /// The counts. There are none when the run did not count.
    pub counts: Option<ResultCounts>,
    /// The page with the results at the provider.
    pub report_url: Option<String>,
    /// What went wrong.
    pub error: Option<String>,
    /// The counts of each evaluator, by its name.
    pub per_evaluator: BTreeMap<String, ResultCounts>,
    /// The results of the items, when the provider gives them.
    pub items: Vec<EvalItemResult>,
    /// The results of each agent of a workflow, by its name.
    pub sub_results: BTreeMap<String, Self>,
}

impl EvalResults {
    /// A completed run without counts.
    pub fn new(provider: impl Into<String>) -> Self {
        Self {
            provider: provider.into(),
            eval_id: String::new(),
            run_id: String::new(),
            status: RunStatus::COMPLETED,
            counts: None,
            report_url: None,
            error: None,
            per_evaluator: BTreeMap::new(),
            items: Vec::new(),
            sub_results: BTreeMap::new(),
        }
    }

    /// A completed run with these items. It counts the items, and the scores of each evaluator.
    pub fn from_items(provider: impl Into<String>, items: Vec<EvalItemResult>) -> Self {
        let mut counts = ResultCounts::default();
        let mut results = Self::new(provider);
        for item in &items {
            if item.is_error() {
                counts.errored += 1;
            } else {
                counts.add(item.is_passed());
            }
            for score in &item.scores {
                let Some(passed) = score.passed else { continue };
                let counts = results.per_evaluator.entry(score.name.clone());
                counts.or_default().add(passed);
            }
        }
        results.counts = Some(counts);
        results.items = items;
        results
    }

    /// Sets the counts.
    #[must_use]
    pub fn with_counts(mut self, counts: ResultCounts) -> Self {
        self.counts = Some(counts);
        self
    }

    /// Adds the results of an agent of a workflow.
    #[must_use]
    pub fn with_sub_result(mut self, name: impl Into<String>, results: Self) -> Self {
        self.sub_results.insert(name.into(), results);
        self
    }

    /// How many passed.
    #[must_use]
    pub fn passed(&self) -> u64 {
        self.counts.unwrap_or_default().passed
    }

    /// How many failed.
    #[must_use]
    pub fn failed(&self) -> u64 {
        self.counts.unwrap_or_default().failed
    }

    /// For how many the evaluation itself failed.
    #[must_use]
    pub fn errored(&self) -> u64 {
        self.counts.unwrap_or_default().errored
    }

    /// How many have a decision: passed and failed.
    #[must_use]
    pub fn total(&self) -> u64 {
        self.passed().saturating_add(self.failed())
    }

    /// True when the run is complete, at least one item passed, and nothing failed, also in the results of the agents of a workflow.
    ///
    /// A run that has no counts and has results of agents follows those.
    #[must_use]
    pub fn all_passed(&self) -> bool {
        let own = match self.counts {
            Some(counts) => counts.all_passed(),
            None => !self.sub_results.is_empty(),
        };
        self.status == RunStatus::COMPLETED
            && own
            && self.sub_results.values().all(Self::all_passed)
    }

    /// Fails when not [all passed](Self::all_passed).
    ///
    /// # Errors
    ///
    /// Something did not pass. The text says how many, and names what failed.
    pub fn ensure_passed(&self) -> Result<(), EvalNotPassed> {
        if self.all_passed() {
            return Ok(());
        }
        Err(self.not_passed(&format!(
            "Eval run {} {}: {} passed, {} failed.",
            self.run_id,
            self.status,
            self.passed(),
            self.failed()
        )))
    }

    /// The same as [`ensure_passed`](Self::ensure_passed). The text of the error starts with this message in place of the counts.
    ///
    /// # Errors
    ///
    /// Something did not pass.
    pub fn ensure_passed_or(&self, message: &str) -> Result<(), EvalNotPassed> {
        if self.all_passed() {
            return Ok(());
        }
        Err(self.not_passed(message))
    }

    fn not_passed(&self, message: &str) -> EvalNotPassed {
        let mut parts = vec![message.to_owned()];
        if self.errored() > 0 {
            parts.push(format!("{} errored.", self.errored()));
        }
        if let Some(url) = &self.report_url {
            parts.push(format!("See {url} for details."));
        }
        if let Some(error) = &self.error {
            parts.push(format!("Error: {error}"));
        }
        let failed = self.sub_results.iter();
        let failed = failed.filter(|(_, results)| !results.all_passed());
        let failed: Vec<_> = failed.map(|(name, _)| name.as_str()).collect();
        if !failed.is_empty() {
            parts.push(format!("Failed: {}.", failed.join(", ")));
        }
        let errors = self.items.iter().filter(|item| item.is_error());
        let errors = errors.map(|item| {
            let code = item.error_code.as_deref().filter(|code| !code.is_empty());
            format!("{}: {}", item.item_id, code.unwrap_or("unknown"))
        });
        let errors: Vec<_> = errors.collect();
        if !errors.is_empty() {
            parts.push(format!("Errored items: {}.", errors.join(", ")));
        }
        EvalNotPassed::new(parts.join(" "))
    }

    /// Fails when a score is too low, also in the results of the agents of a workflow.
    ///
    /// # Errors
    ///
    /// A score is too low, or there is no score that the gate asks for.
    pub fn ensure(&self, gate: &Gate) -> Result<(), EvalNotPassed> {
        gate.check(self)
    }

    /// Fails when an item failed or has an error, also in the results of the agents of a workflow.
    ///
    /// # Errors
    ///
    /// At least one item is not good. The text names the first ones.
    pub fn ensure_no_failed_items(&self) -> Result<(), EvalNotPassed> {
        let mut bad = Vec::new();
        walk(self, &mut |item| {
            if item.is_failed() || item.is_error() {
                bad.push(format!("{}:{}", item.item_id, item.status));
            }
        });
        if bad.is_empty() {
            return Ok(());
        }
        let text = format!("{} item(s) failed or errored: {}", bad.len(), few(&bad));
        Err(EvalNotPassed::new(text))
    }
}
