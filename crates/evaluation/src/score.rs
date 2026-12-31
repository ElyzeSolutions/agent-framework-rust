//! What an evaluator says about one item.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;

use crate::ItemStatus;

/// The score of one part of a rubric.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RubricScore {
    /// The id of the part.
    pub id: String,
    /// The score. There is none when the part does not apply to the item.
    pub score: Option<i32>,
    /// The part applies to the item.
    pub applicable: bool,
    /// How much the part counts.
    pub weight: i32,
    /// Why the evaluator gave this score.
    pub reason: String,
}

impl RubricScore {
    /// The score of one part.
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        score: Option<i32>,
        applicable: bool,
        weight: i32,
        reason: impl Into<String>,
    ) -> Self {
        Self {
            id: id.into(),
            score,
            applicable,
            weight,
            reason: reason.into(),
        }
    }
}

/// What one evaluator says about one item.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EvalScoreResult {
    /// The name of the evaluator, for example `relevance`.
    pub name: String,
    /// The score.
    pub score: f64,
    /// Whether the score is good enough. `None`: the evaluator does not decide it.
    pub passed: Option<bool>,
    /// The raw output of the evaluator, for example its reason.
    pub sample: Option<JsonMap>,
    /// The scores of the parts, when the evaluator has a rubric.
    pub dimensions: Vec<RubricScore>,
}

impl EvalScoreResult {
    /// A score without a decision.
    pub fn new(name: impl Into<String>, score: f64) -> Self {
        Self {
            name: name.into(),
            score,
            passed: None,
            sample: None,
            dimensions: Vec::new(),
        }
    }

    /// Says whether the score is good enough.
    #[must_use]
    pub fn with_passed(mut self, passed: bool) -> Self {
        self.passed = Some(passed);
        self
    }

    /// Adds the raw output of the evaluator.
    #[must_use]
    pub fn with_sample(mut self, sample: JsonMap) -> Self {
        self.sample = Some(sample);
        self
    }

    /// Adds the scores of the parts.
    #[must_use]
    pub fn with_dimensions(mut self, dimensions: Vec<RubricScore>) -> Self {
        self.dimensions = dimensions;
        self
    }
}

/// The result of one item.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct EvalItemResult {
    /// The id that the provider gave to the item.
    pub item_id: String,
    /// How it ended.
    pub status: ItemStatus,
    /// One score for each evaluator.
    pub scores: Vec<EvalScoreResult>,
    /// The kind of the error, when the evaluation failed.
    pub error_code: Option<String>,
    /// The text of the error, for a person.
    pub error_message: Option<String>,
    /// The id of the answer at the service.
    pub response_id: Option<String>,
    /// The question.
    pub input_text: Option<String>,
    /// The answer.
    pub output_text: Option<String>,
    /// The tokens that the evaluation used, by the names of the provider, for example `total_tokens`.
    pub token_usage: BTreeMap<String, u64>,
    /// More data of the provider.
    pub metadata: JsonMap,
}

impl EvalItemResult {
    /// A result without scores.
    pub fn new(item_id: impl Into<String>, status: impl Into<ItemStatus>) -> Self {
        Self {
            item_id: item_id.into(),
            status: status.into(),
            scores: Vec::new(),
            error_code: None,
            error_message: None,
            response_id: None,
            input_text: None,
            output_text: None,
            token_usage: BTreeMap::new(),
            metadata: JsonMap::new(),
        }
    }

    /// A result that follows from its scores. It passes when there is a score and no evaluator says no. Without a score, nothing proves
    /// that the item is good. A score without a decision is only for information.
    pub fn from_scores(item_id: impl Into<String>, scores: Vec<EvalScoreResult>) -> Self {
        let is_good = !scores.is_empty() && scores.iter().all(|score| score.passed != Some(false));
        let status = if is_good {
            ItemStatus::PASS
        } else {
            ItemStatus::FAIL
        };
        Self::new(item_id, status).with_scores(scores)
    }

    /// Sets the scores. The status stays.
    #[must_use]
    pub fn with_scores(mut self, scores: Vec<EvalScoreResult>) -> Self {
        self.scores = scores;
        self
    }

    /// True when the evaluation itself failed. It says nothing about the answer.
    #[must_use]
    pub fn is_error(&self) -> bool {
        matches!(self.status.as_str(), "error" | "errored")
    }

    /// True when all evaluators passed.
    #[must_use]
    pub fn is_passed(&self) -> bool {
        self.status == ItemStatus::PASS
    }

    /// True when at least one evaluator did not pass.
    #[must_use]
    pub fn is_failed(&self) -> bool {
        self.status == ItemStatus::FAIL
    }
}

/// Names an evaluator with a rubric that a service keeps already.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct GeneratedEvaluatorRef {
    /// The name at the service.
    pub name: String,
    /// The version. `None` is the newest one at the time of the run, so two runs can use two versions. A test in a build needs a version.
    pub version: Option<String>,
    /// The name in results. `None` is `name`.
    pub display_name: Option<String>,
}

impl GeneratedEvaluatorRef {
    /// This version of the evaluator.
    pub fn new(name: impl Into<String>, version: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: Some(version.into()),
            display_name: None,
        }
    }

    /// The newest version at the time of the run.
    pub fn latest(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            version: None,
            display_name: None,
        }
    }

    /// Sets the name in results.
    #[must_use]
    pub fn with_display_name(mut self, name: impl Into<String>) -> Self {
        self.display_name = Some(name.into());
        self
    }
}
