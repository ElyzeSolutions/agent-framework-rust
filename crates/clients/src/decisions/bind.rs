//! Makes a value of the answers.

use std::collections::{HashMap, HashSet};

use agent_framework_core::decision::{
    DecisionAnswer, DecisionForm, DecisionItem, DecisionQuestion, DecisionResponse, DecisionValue,
};
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::definition::DecisionDefinition;

/// The answers of a request as a value.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Decision<T> {
    /// The value.
    pub value: T,
    /// The whole response, with the probabilities of all candidates and levels. The names of its answers are the names of the fields.
    pub response: DecisionResponse,
}

/// The questions that got no answer, as a detail of an [`Error`]. The [`DecisionResponse`] is another detail: it has the reasons.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct UnansweredQuestions {
    /// The ids of the questions.
    pub ids: Vec<String>,
}

fn unusable(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::IntegrationInvalidResponse, text)
}

impl<T: DeserializeOwned> DecisionDefinition<T> {
    /// Makes the value of a response that you have already.
    ///
    /// # Errors
    ///
    /// As for [`decide`](Self::decide). Each error has the [`DecisionResponse`] as a detail.
    pub fn bind(&self, response: DecisionResponse) -> Result<Decision<T>> {
        match self.value(&response) {
            Ok(value) => Ok(Decision { value, response }),
            Err(error) => Err(error.with_detail(response)),
        }
    }

    fn value(&self, response: &DecisionResponse) -> Result<T> {
        let mut answers = HashMap::new();
        for answer in &response.answers {
            answers.entry(answer.question_id()).or_insert(answer);
        }
        let mut fields = JsonMap::new();
        let mut ids = Vec::new();
        for question in self.questions() {
            let id = &question.id;
            let answer = answers.get(id.as_str());
            let answer =
                answer.ok_or_else(|| unusable(format!("The question '{id}' has no answer.")))?;
            match self.field(question, answer)? {
                Some(value) => {
                    fields.insert(id.clone(), value);
                }
                None => ids.push(id.clone()),
            }
        }
        if !ids.is_empty() {
            let names = ids.join("', '");
            let text = format!("The service did not answer the question(s) '{names}'.");
            return Err(unusable(text).with_detail(UnansweredQuestions { ids }));
        }
        serde_json::from_value(Value::Object(fields)).map_err(|error| {
            let text = format!("The answers do not fit the type: {error}");
            unusable(text).with_source(error)
        })
    }

    /// The value of a field. `None`: the service did not answer.
    fn field(&self, question: &DecisionQuestion, answer: &DecisionAnswer) -> Result<Option<Value>> {
        let id = &question.id;
        if !is_fitting(question, answer.value()) {
            let text = format!(
                "The answer to the question '{id}' has another kind, or a candidate or level that nobody asked for."
            );
            return Err(unusable(text));
        }
        Ok(Some(match answer.value() {
            DecisionValue::Binary { true_probability } => Value::from(*true_probability),
            DecisionValue::Choice { selected, .. } => Value::from(selected.as_str()),
            DecisionValue::Score { score, .. } => {
                let score = if self.means.contains(id) {
                    answer.expected_score(question)?
                } else {
                    *score
                };
                let score =
                    score.ok_or_else(|| unusable(format!("The answer to '{id}' has no score.")))?;
                Value::from(score)
            }
            _ => return Ok(None),
        }))
    }
}

/// True when the answer is one of the possible outcomes. A service can leave out some probabilities.
fn is_fitting(question: &DecisionQuestion, value: &DecisionValue) -> bool {
    match (&question.form, value) {
        (_, DecisionValue::Unanswered { kind, .. }) => *kind == question.kind(),
        (DecisionForm::Binary { .. }, DecisionValue::Binary { .. }) => true,
        (
            DecisionForm::Choice { candidates },
            DecisionValue::Choice {
                selected,
                probabilities,
            },
        ) => {
            let used = probabilities.iter().map(|one| &one.id);
            has_all(candidates, used.chain([selected]))
        }
        (
            DecisionForm::Score { levels },
            DecisionValue::Score {
                score,
                probabilities,
            },
        ) => {
            let last = u32::try_from(levels.len().saturating_sub(1)).unwrap_or(u32::MAX);
            score.is_none_or(|score| score <= f64::from(last))
                && has_all(levels, probabilities.iter().map(|one| &one.id))
        }
        _ => false,
    }
}

fn has_all<'a>(items: &[DecisionItem], mut ids: impl Iterator<Item = &'a String>) -> bool {
    let known: HashSet<&String> = items.iter().map(|item| &item.id).collect();
    ids.all(|id| known.contains(id))
}
