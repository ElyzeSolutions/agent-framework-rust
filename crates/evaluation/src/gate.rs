//! The lowest score that a build accepts.

use std::collections::BTreeSet;

use crate::{EvalItemResult, EvalNotPassed, EvalResults, RubricScore};

/// How many places a message names.
const SHOWN: usize = 5;

/// The lowest score that is good enough. [`EvalResults::ensure`] uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct Gate {
    minimum: f64,
    dimension: Option<String>,
    evaluator: Option<String>,
    must_apply: bool,
    message: Option<String>,
}

impl Gate {
    fn new(minimum: f64, dimension: Option<String>) -> Self {
        Self {
            minimum,
            dimension,
            evaluator: None,
            must_apply: false,
            message: None,
        }
    }

    /// Each score must be this number or more.
    #[must_use]
    pub fn score(minimum: f64) -> Self {
        Self::new(minimum, None)
    }

    /// The score of this part of a rubric must be this number or more. An item where the part does not apply counts only after
    /// [`must_apply`](Self::must_apply).
    pub fn dimension(id: impl Into<String>, minimum: f64) -> Self {
        Self::new(minimum, Some(id.into()))
    }

    /// Looks only at the scores of this evaluator. For [`score`](Self::score), the evaluator must have a score.
    #[must_use]
    pub fn evaluator(mut self, name: impl Into<String>) -> Self {
        self.evaluator = Some(name.into());
        self
    }

    /// For [`dimension`](Self::dimension): the part must apply to each item.
    #[must_use]
    pub fn must_apply(mut self) -> Self {
        self.must_apply = true;
        self
    }

    /// Sets the whole text of the error.
    #[must_use]
    pub fn message(mut self, text: impl Into<String>) -> Self {
        self.message = Some(text.into());
        self
    }

    pub(crate) fn check(&self, results: &EvalResults) -> Result<(), EvalNotPassed> {
        let problems = match &self.dimension {
            Some(id) => self.check_dimension(results, id),
            None => self.check_scores(results),
        };
        if problems.is_empty() {
            return Ok(());
        }
        let text = self.message.clone();
        Err(EvalNotPassed::new(
            text.unwrap_or_else(|| problems.join("; ")),
        ))
    }

    fn looks_at(&self, evaluator: &str) -> bool {
        let wanted = self.evaluator.as_deref();
        wanted.is_none_or(|wanted| wanted == evaluator)
    }

    /// A score that is not a finite number is never good enough.
    fn accepts(&self, score: f64) -> bool {
        score.is_finite() && self.minimum.is_finite() && score >= self.minimum
    }

    fn check_scores(&self, results: &EvalResults) -> Vec<String> {
        let (mut low, mut known) = (Vec::new(), BTreeSet::new());
        walk(results, &mut |item| {
            for score in &item.scores {
                known.insert(score.name.clone());
                if self.looks_at(&score.name) && !self.accepts(score.score) {
                    low.push(format!(
                        "{}/{}={:.3}",
                        item.item_id, score.name, score.score
                    ));
                }
            }
        });
        if let Some(name) = self
            .evaluator
            .as_ref()
            .filter(|name| !known.contains(*name))
        {
            let known = if known.is_empty() {
                "none".to_owned()
            } else {
                known.into_iter().collect::<Vec<_>>().join(", ")
            };
            return vec![format!(
                "No scores found for evaluator '{name}'. Available evaluator(s): {known}"
            )];
        }
        if low.is_empty() {
            return Vec::new();
        }
        let of = self.evaluator.as_ref();
        let of = of.map_or_else(String::new, |name| format!(" for {name}"));
        let (count, minimum) = (low.len(), self.minimum);
        vec![format!(
            "{count} score(s) below threshold {minimum}{of}: {}",
            few(&low)
        )]
    }

    fn check_dimension(&self, results: &EvalResults, id: &str) -> Vec<String> {
        let (mut low, mut missing) = (Vec::new(), Vec::new());
        let (mut has_parts, mut is_known) = (false, false);
        walk(results, &mut |item| {
            let mut applies = false;
            for score in item
                .scores
                .iter()
                .filter(|score| self.looks_at(&score.name))
            {
                has_parts |= !score.dimensions.is_empty();
                for part in score.dimensions.iter().filter(|part| part.id == id) {
                    is_known = true;
                    if !part.applicable {
                        continue;
                    }
                    applies = true;
                    if !part.score.is_some_and(|score| self.accepts(score.into())) {
                        let place = format!("{}/{}/{id}", item.item_id, score.name);
                        low.push(format!("{place}={}", shown(part)));
                    }
                }
            }
            if self.must_apply && !applies {
                missing.push(item.item_id.clone());
            }
        });
        let mut problems = Vec::new();
        if has_parts && !is_known {
            let of = self.evaluator.as_ref();
            let of = of.map_or_else(String::new, |name| format!(" for evaluator '{name}'"));
            problems.push(format!("Dimension '{id}' was not found in results{of}."));
        }
        if !low.is_empty() {
            problems.push(format!(
                "{} dimension score(s) for '{id}' below {}: {}",
                low.len(),
                self.minimum,
                few(&low)
            ));
        }
        if !missing.is_empty() {
            problems.push(format!(
                "Dimension '{id}' not applicable on {} item(s): {}",
                missing.len(),
                few(&missing)
            ));
        }
        problems
    }
}

fn shown(part: &RubricScore) -> String {
    part.score
        .map_or_else(|| "none".to_owned(), |score| score.to_string())
}

/// Visits all items, first the own ones and then those of the agents of a workflow.
pub(crate) fn walk(results: &EvalResults, visit: &mut impl FnMut(&EvalItemResult)) {
    results.items.iter().for_each(&mut *visit);
    for sub in results.sub_results.values() {
        walk(sub, visit);
    }
}

/// The first places, and how many more there are.
pub(crate) fn few(places: &[String]) -> String {
    let shown: Vec<_> = places.iter().take(SHOWN).map(String::as_str).collect();
    let shown = shown.join(", ");
    match places.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} (+{more} more)"),
    }
}
