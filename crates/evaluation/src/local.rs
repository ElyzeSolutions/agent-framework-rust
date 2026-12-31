//! Runs checks in this program.

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{JsonMap, Result};
use futures_util::future::try_join_all;

use crate::stop::until_stopped;
use crate::{
    Check, CheckResult, EvalContext, EvalItem, EvalItemResult, EvalResults, EvalScoreResult,
    Evaluator,
};

/// Runs checks in this program, without a service. An item passes when it has at least one check and all its checks pass.
///
/// ```
/// use agent_framework_evaluation::{Case, Check, LocalEvaluator, keyword_check};
///
/// let local = LocalEvaluator::new([
///     keyword_check(["weather"], Case::Ignore),
///     Check::new("is_short", |item| item.response().len() < 2000),
/// ]);
/// ```
#[derive(Debug, Clone, Default)]
pub struct LocalEvaluator {
    checks: Vec<Check>,
}

impl LocalEvaluator {
    /// An evaluator with these checks.
    pub fn new(checks: impl IntoIterator<Item = Check>) -> Self {
        Self {
            checks: checks.into_iter().collect(),
        }
    }

    pub(crate) fn push(&mut self, check: Check) {
        self.checks.push(check);
    }

    async fn run(&self, items: &[EvalItem], context: &EvalContext) -> Result<EvalResults> {
        let mut problems = Vec::new();
        let mut results = Vec::with_capacity(items.len());
        for (place, item) in items.iter().enumerate() {
            let checks = try_join_all(self.checks.iter().map(|check| check.run(item)));
            let checks = until_stopped(&context.stop, checks).await?;
            let mut scores = Vec::with_capacity(checks.len());
            for result in checks {
                let score = score(result);
                if score.passed == Some(false) {
                    problems.push(format!("{}: {}", score.name, reason(&score)));
                }
                scores.push(score);
            }
            let mut result = EvalItemResult::from_scores(place.to_string(), scores);
            result.input_text = Some(item.query());
            result.output_text = Some(item.response());
            results.push(result);
        }
        let mut results = EvalResults::from_items(self.name(), results);
        "local".clone_into(&mut results.eval_id);
        results.run_id.clone_from(&context.name);
        results.error = (!problems.is_empty()).then(|| problems.join("; "));
        Ok(results)
    }
}

/// The key of the reason in the sample of a score.
const REASON: &str = "reason";

fn score(result: CheckResult) -> EvalScoreResult {
    let score = result.score.unwrap_or(f64::from(u8::from(result.passed)));
    let name = result.check_name.unwrap_or_default();
    let score = EvalScoreResult::new(name, score).with_passed(result.passed);
    if result.reason.is_empty() {
        return score;
    }
    score.with_sample(JsonMap::from_iter([(
        REASON.to_owned(),
        result.reason.into(),
    )]))
}

fn reason(score: &EvalScoreResult) -> &str {
    let reason = score.sample.as_ref().and_then(|sample| sample.get(REASON));
    reason
        .and_then(|reason| reason.as_str())
        .unwrap_or_default()
}

impl Evaluator for LocalEvaluator {
    fn name(&self) -> &'static str {
        "Local"
    }

    /// Runs the checks of one item at the same time, and the items one after another. A check that fails ends the run.
    fn evaluate<'a>(
        &'a self,
        items: &'a [EvalItem],
        context: &'a EvalContext,
    ) -> BoxFuture<'a, Result<EvalResults>> {
        Box::pin(self.run(items, context))
    }
}
