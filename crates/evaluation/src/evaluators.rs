//! Several evaluators for the same items.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use futures_util::future::try_join_all;

use crate::{Check, EvalContext, EvalItem, EvalResults, Evaluator, LocalEvaluator};

/// Evaluators and single checks. Checks that stand side by side share one [`LocalEvaluator`], so they give one result together.
#[derive(Clone, Default)]
pub struct Evaluators(Vec<Entry>);

#[derive(Clone)]
enum Entry {
    Evaluator(Arc<dyn Evaluator>),
    Checks(LocalEvaluator),
}

impl Entry {
    fn as_evaluator(&self) -> &dyn Evaluator {
        match self {
            Self::Evaluator(evaluator) => evaluator.as_ref(),
            Self::Checks(checks) => checks,
        }
    }
}

impl Evaluators {
    /// Adds an evaluator.
    #[must_use]
    pub fn evaluator(mut self, evaluator: impl Evaluator + 'static) -> Self {
        self.0.push(Entry::Evaluator(Arc::new(evaluator)));
        self
    }

    /// Adds a check.
    #[must_use]
    pub fn check(mut self, check: Check) -> Self {
        if let Some(Entry::Checks(checks)) = self.0.last_mut() {
            checks.push(check);
        } else {
            self.0.push(Entry::Checks(LocalEvaluator::new([check])));
        }
        self
    }

    /// An empty list of results looks as if nothing failed, so it is an error to have no evaluator. Ask this before the work that makes
    /// the items, because that work costs money.
    ///
    /// # Errors
    ///
    /// There is no evaluator and no check.
    pub fn ensure_some(&self) -> Result<()> {
        if !self.0.is_empty() {
            return Ok(());
        }
        let text = "Add an evaluator or a check. Without one, nothing scores the answers.";
        Err(Error::new(ErrorKind::InvalidValue, text))
    }

    /// Runs all evaluators at the same time. There is one result for each of them, in their order. With more than one evaluator, the name
    /// of each run ends with the name of its evaluator.
    ///
    /// # Errors
    ///
    /// There is no evaluator, or one of them failed. The others are dropped then.
    pub async fn evaluate(
        &self,
        items: &[EvalItem],
        context: &EvalContext,
    ) -> Result<Vec<EvalResults>> {
        self.ensure_some()?;
        let is_one = self.0.len() == 1;
        let runs = self.0.iter().map(async |entry| {
            let evaluator = entry.as_evaluator();
            let mut context = context.clone();
            if !is_one {
                context.name = format!("{} ({})", context.name, evaluator.name());
            }
            evaluator.evaluate(items, &context).await
        });
        try_join_all(runs).await
    }
}
