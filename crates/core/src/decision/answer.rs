//! What a client gives.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{Hash, Hasher};

use agent_framework_types::{JsonMap, Result, UsageDetails};
use serde::de::{DeserializeOwned, Error as _};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{DecisionForm, DecisionKind, DecisionQuestion, invalid};

/// The answer to one question. Its numbers are checked: each probability is between 0 and 1.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
pub struct DecisionAnswer {
    question_id: String,
    #[serde(flatten)]
    value: DecisionValue,
    /// More values of the provider.
    #[serde(default, skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
}

/// What came out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "$type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum DecisionValue {
    /// Yes or no.
    Binary {
        /// How probable a yes is.
        true_probability: f64,
    },
    /// One of the candidates.
    Choice {
        /// The id of the candidate that the service chose.
        #[serde(rename = "selectedCandidateId")]
        selected: String,
        /// How probable each candidate is. A service can leave some of them out, and the sum is not always 1.
        probabilities: Vec<DecisionProbability>,
    },
    /// A place on the scale.
    Score {
        /// The place that the service named: 0 is the first level.
        #[serde(default)]
        score: Option<f64>,
        /// How probable each level is, as for a choice.
        probabilities: Vec<DecisionProbability>,
    },
    /// The service gave no answer to this question.
    Unanswered {
        /// What the question asked for.
        kind: DecisionKind,
        /// Why, when the service says it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<UnansweredReason>,
    },
}

/// How probable one candidate or one level is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DecisionProbability {
    /// The id of the candidate or of the level.
    pub id: String,
    /// The probability, from 0 to 1.
    pub value: f64,
}

impl<I: Into<String>> From<(I, f64)> for DecisionProbability {
    fn from((id, value): (I, f64)) -> Self {
        let id = id.into();
        Self { id, value }
    }
}

impl DecisionValue {
    /// What the question asked for.
    #[must_use]
    pub fn kind(&self) -> DecisionKind {
        match self {
            Self::Binary { .. } => DecisionKind::Binary,
            Self::Choice { .. } => DecisionKind::Choice,
            Self::Score { .. } => DecisionKind::Score,
            Self::Unanswered { kind, .. } => *kind,
        }
    }

    fn check(&self) -> Result<()> {
        match self {
            Self::Binary { true_probability } => check_probability(*true_probability),
            Self::Choice {
                selected,
                probabilities,
            } => {
                if selected.trim().is_empty() {
                    return Err(invalid("The answer to a choice needs a candidate."));
                }
                check_distribution(probabilities)
            }
            Self::Score {
                score,
                probabilities,
            } => {
                if score.is_some_and(|score| !score.is_finite() || score < 0.0) {
                    return Err(invalid("A score must be a number that is 0 or more."));
                }
                check_distribution(probabilities)
            }
            Self::Unanswered { .. } => Ok(()),
        }
    }
}

fn check_probability(value: f64) -> Result<()> {
    if (0.0..=1.0).contains(&value) {
        return Ok(());
    }
    let text = format!("A probability must be between 0 and 1, but it is {value}.");
    Err(invalid(text))
}

fn check_distribution(probabilities: &[DecisionProbability]) -> Result<()> {
    let mut ids = HashSet::new();
    for DecisionProbability { id, value } in probabilities {
        check_probability(*value)?;
        if id.trim().is_empty() {
            return Err(invalid("A probability needs an id."));
        }
        if !ids.insert(id) {
            return Err(invalid(format!("'{id}' has two probabilities.")));
        }
    }
    Ok(())
}

fn read_candidate<T: DeserializeOwned>(id: &str) -> Result<T> {
    let value = serde_json::from_value(Value::from(id));
    value.map_err(|error| {
        let text = format!("The type does not have the candidate '{id}': {error}");
        invalid(text).with_source(error)
    })
}

impl DecisionAnswer {
    /// An answer to the question with this id.
    ///
    /// # Errors
    ///
    /// The id is empty, a probability is not between 0 and 1, an outcome has two of them, or the score is no place on a scale.
    pub fn new(question_id: impl Into<String>, value: DecisionValue) -> Result<Self> {
        let answer = Self {
            question_id: question_id.into(),
            value,
            additional_properties: JsonMap::new(),
        };
        answer.check()?;
        Ok(answer)
    }

    fn check(&self) -> Result<()> {
        if self.question_id.trim().is_empty() {
            return Err(invalid("An answer needs the id of its question."));
        }
        self.value.check()
    }

    /// Yes or no.
    ///
    /// # Errors
    ///
    /// As for [`new`](Self::new).
    pub fn binary(question_id: impl Into<String>, true_probability: f64) -> Result<Self> {
        Self::new(question_id, DecisionValue::Binary { true_probability })
    }

    /// The candidate that the service chose, and how probable each one is.
    ///
    /// # Errors
    ///
    /// As for [`new`](Self::new).
    pub fn choice<T: Into<DecisionProbability>>(
        question_id: impl Into<String>,
        selected: impl Into<String>,
        probabilities: impl IntoIterator<Item = T>,
    ) -> Result<Self> {
        let value = DecisionValue::Choice {
            selected: selected.into(),
            probabilities: probabilities.into_iter().map(Into::into).collect(),
        };
        Self::new(question_id, value)
    }

    /// The place on the scale, and how probable each level is.
    ///
    /// # Errors
    ///
    /// As for [`new`](Self::new).
    pub fn score<T: Into<DecisionProbability>>(
        question_id: impl Into<String>,
        score: impl Into<Option<f64>>,
        probabilities: impl IntoIterator<Item = T>,
    ) -> Result<Self> {
        let value = DecisionValue::Score {
            score: score.into(),
            probabilities: probabilities.into_iter().map(Into::into).collect(),
        };
        Self::new(question_id, value)
    }

    /// No answer.
    ///
    /// # Errors
    ///
    /// The id is empty.
    pub fn unanswered(
        question_id: impl Into<String>,
        kind: DecisionKind,
        reason: impl Into<Option<UnansweredReason>>,
    ) -> Result<Self> {
        let reason = reason.into();
        Self::new(question_id, DecisionValue::Unanswered { kind, reason })
    }

    /// The id of the question.
    #[must_use]
    pub fn question_id(&self) -> &str {
        &self.question_id
    }

    /// What came out.
    #[must_use]
    pub fn value(&self) -> &DecisionValue {
        &self.value
    }

    /// What the question asked for.
    #[must_use]
    pub fn kind(&self) -> DecisionKind {
        self.value.kind()
    }

    /// The chosen candidate as a value of your type, for example an enum whose names in JSON are the ids of the candidates.
    ///
    /// # Errors
    ///
    /// The answer is no choice, or your type does not have the candidate.
    pub fn selected<T: DeserializeOwned>(&self) -> Result<T> {
        let DecisionValue::Choice { selected, .. } = &self.value else {
            let text = format!(
                "The answer to question '{}' is no choice.",
                self.question_id
            );
            return Err(invalid(text));
        };
        read_candidate(selected)
    }

    /// How probable each candidate is, with the candidates as values of your type. See [`selected`](Self::selected).
    ///
    /// # Errors
    ///
    /// The answer is no choice, or your type does not have one of the candidates.
    pub fn distribution<T: DeserializeOwned>(&self) -> Result<Vec<(T, f64)>> {
        let DecisionValue::Choice { probabilities, .. } = &self.value else {
            let text = format!(
                "The answer to question '{}' is no choice.",
                self.question_id
            );
            return Err(invalid(text));
        };
        let probabilities = probabilities.iter();
        let read = |one: &DecisionProbability| Ok((read_candidate(&one.id)?, one.value));
        probabilities.map(read).collect()
    }

    /// The mean place on the scale, from the probabilities of the levels. Probabilities of unknown levels do not count. `None`: no
    /// level has a probability above 0.
    ///
    /// # Errors
    ///
    /// The question is another one, or one of the two is not about a scale.
    pub fn expected_score(&self, question: &DecisionQuestion) -> Result<Option<f64>> {
        if question.id != self.question_id {
            let text = format!(
                "The answer belongs to question '{}' and not to '{}'.",
                self.question_id, question.id
            );
            return Err(invalid(text));
        }
        let (DecisionValue::Score { probabilities, .. }, DecisionForm::Score { levels }) =
            (&self.value, &question.form)
        else {
            let text = format!("Question '{}' has no scale.", question.id);
            return Err(invalid(text));
        };
        let places = (0_u32..).map(f64::from);
        let places = levels.iter().map(|level| level.id.as_str()).zip(places);
        let places: HashMap<&str, f64> = places.collect();
        let (mut total, mut weighted) = (0.0, 0.0);
        for DecisionProbability { id, value } in probabilities {
            if let Some(place) = places.get(id.as_str()) {
                total += value;
                weighted += value * place;
            }
        }
        Ok((total > 0.0).then(|| weighted / total))
    }
}

impl Serialize for DecisionAnswer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DecisionAnswer {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let answer = Self::deserialize(source)?;
        answer.check().map_err(D::Error::custom)?;
        Ok(answer)
    }
}

/// Why a question has no answer. Capital letters do not matter when two reasons are compared.
#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub struct UnansweredReason(String);

impl UnansweredReason {
    /// The word for a refusal.
    const REFUSAL: &str = "refusal";

    /// A reason with the word of the service.
    ///
    /// # Errors
    ///
    /// The word is empty.
    pub fn new(reason: impl Into<String>) -> Result<Self> {
        let reason = reason.into();
        if reason.trim().is_empty() {
            return Err(invalid("A reason needs a text."));
        }
        Ok(Self(reason))
    }

    /// The model refused to answer.
    #[must_use]
    pub fn refusal() -> Self {
        Self(Self::REFUSAL.to_owned())
    }

    /// The word of the service.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True when the model refused to answer.
    #[must_use]
    pub fn is_refusal(&self) -> bool {
        self.0.eq_ignore_ascii_case(Self::REFUSAL)
    }
}

impl<'de> Deserialize<'de> for UnansweredReason {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(source)?).map_err(D::Error::custom)
    }
}

impl PartialEq for UnansweredReason {
    fn eq(&self, other: &Self) -> bool {
        self.0.eq_ignore_ascii_case(&other.0)
    }
}

impl Eq for UnansweredReason {}

impl Hash for UnansweredReason {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.to_ascii_lowercase().hash(state);
    }
}

impl fmt::Display for UnansweredReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// All answers of one request.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct DecisionResponse {
    /// The answers. A client gives them in the order of the questions.
    pub answers: Vec<DecisionAnswer>,
    /// The model that answered.
    #[serde(rename = "modelId", skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The tokens of the request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<UsageDetails>,
    /// More values of the provider.
    #[serde(skip_serializing_if = "JsonMap::is_empty")]
    pub additional_properties: JsonMap,
}

impl DecisionResponse {
    /// Only the answers.
    #[must_use]
    pub fn new(answers: Vec<DecisionAnswer>) -> Self {
        Self {
            answers,
            ..Self::default()
        }
    }

    /// The answer to the question with this id.
    ///
    /// # Errors
    ///
    /// There is none.
    pub fn answer(&self, question_id: &str) -> Result<&DecisionAnswer> {
        let mut answers = self.answers.iter();
        let answer = answers.find(|answer| answer.question_id == question_id);
        answer.ok_or_else(|| {
            invalid(format!(
                "No answer exists for the question '{question_id}'."
            ))
        })
    }
}
