//! What the service answers.

use std::collections::BTreeMap;

use agent_framework_core::types::{Error, JsonMap, UsageDetails};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::errors::wrong_answer;

/// The answer to one question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Answer {
    /// Yes or no.
    Noul {
        /// From 0 for no to 1 for yes.
        noul: f64,
    },
    /// A label.
    Choice {
        /// The label.
        choice: String,
        /// How sure the model is, from 0 to 1.
        confidence: f64,
        /// How likely each label is.
        probabilities: BTreeMap<String, f64>,
    },
    /// A score.
    Score {
        /// The score. It can be between two levels.
        score: f64,
        /// How sure the model is, from 0 to 1.
        confidence: f64,
        /// The descriptions of the levels.
        #[serde(deserialize_with = "levels")]
        legend: BTreeMap<u32, Value>,
        /// How likely each level is.
        #[serde(deserialize_with = "levels")]
        probabilities: BTreeMap<u32, f64>,
    },
    /// A place in an image.
    Box {
        /// The place.
        r#box: BoxCoordinates,
        /// How sure the model is, from 0 to 1.
        confidence: Option<f64>,
    },
}

/// JSON has only texts as keys, and serde does not turn them into numbers inside of an enum with a tag.
fn levels<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    from: D,
) -> Result<BTreeMap<u32, T>, D::Error> {
    let levels = BTreeMap::<String, T>::deserialize(from)?.into_iter();
    let level = |(level, value): (String, T)| Ok((level.parse().map_err(D::Error::custom)?, value));
    levels.map(level).collect()
}

/// The edges of a place, as parts of the height and of the width of the image, from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BoxCoordinates {
    /// From the top.
    pub top: f64,
    /// From the top.
    pub bottom: f64,
    /// From the left.
    pub left: f64,
    /// From the left.
    pub right: f64,
}

/// The tokens of a request, as far as the service counted them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// The tokens of the request.
    pub input_tokens: Option<i64>,
    /// The tokens of the answer.
    pub output_tokens: Option<i64>,
}

impl Usage {
    pub(crate) fn details(self) -> Option<UsageDetails> {
        let total = self.input_tokens.zip(self.output_tokens);
        let counts = [
            (UsageDetails::INPUT, self.input_tokens),
            (UsageDetails::OUTPUT, self.output_tokens),
            (
                UsageDetails::TOTAL,
                total.map(|(input, output)| input.saturating_add(output)),
            ),
        ];
        let counts = counts
            .into_iter()
            .filter_map(|(name, count)| Some((name, count?)));
        let counts: Vec<_> = counts.collect();
        (!counts.is_empty()).then(|| counts.into_iter().collect())
    }
}

/// All answers of a request. The `raw` of an answer has it: `answer.raw.get::<SystemOneResponse>()`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct SystemOneResponse {
    /// The model that answered.
    pub model: String,
    /// The tokens.
    pub usage: Usage,
    /// The answers by the names of their questions.
    #[serde(default)]
    pub answers: BTreeMap<String, Answer>,
    /// The id of the request in the logs of the service. It is not a part of the JSON.
    #[serde(skip)]
    pub request_id: Option<String>,
}

impl SystemOneResponse {
    /// The answer to a yes-or-no question, from 0 to 1.
    #[must_use]
    pub fn noul(&self, name: &str) -> Option<f64> {
        match self.answers.get(name)? {
            Answer::Noul { noul } => Some(*noul),
            _ => None,
        }
    }

    /// The label that the model chose.
    #[must_use]
    pub fn choice(&self, name: &str) -> Option<&str> {
        match self.answers.get(name)? {
            Answer::Choice { choice, .. } => Some(choice),
            _ => None,
        }
    }

    /// The score.
    #[must_use]
    pub fn score(&self, name: &str) -> Option<f64> {
        match self.answers.get(name)? {
            Answer::Score { score, .. } => Some(*score),
            _ => None,
        }
    }

    /// Reads the body of an answer. An answer of a kind that this version does not know is left out with a warning.
    ///
    /// # Errors
    ///
    /// A field is missing or has a wrong form. The error names the field and not its value.
    pub fn read(body: &[u8]) -> Result<Self, Error> {
        let wrong = |place: &str| {
            let text = format!(
                "TypeSafe returned an invalid response: Invalid response data at '{place}'."
            );
            wrong_answer(text)
        };
        let mut body: JsonMap = serde_json::from_slice(body).map_err(|_| wrong(""))?;
        let mut answers = BTreeMap::new();
        match body.remove("answers") {
            None => {}
            Some(Value::Object(all)) => {
                for (name, answer) in all {
                    let Some(kind) = answer.get("type").and_then(Value::as_str) else {
                        return Err(wrong(&format!("answers.{name}.type")));
                    };
                    if !matches!(kind, "noul" | "choice" | "score" | "box") {
                        // The type is a text of the service, so the log does not have it.
                        tracing::warn!("Ignoring an answer of an unknown type");
                        continue;
                    }
                    let answer = serde_json::from_value(answer);
                    let answer = answer.map_err(|_| wrong(&format!("answers.{name}")))?;
                    answers.insert(name, answer);
                }
            }
            Some(_) => return Err(wrong("answers")),
        }
        let usage = body.remove("usage").map(serde_json::from_value);
        let model = body.get("model").and_then(Value::as_str);
        Ok(Self {
            model: model.ok_or_else(|| wrong("model"))?.to_owned(),
            usage: usage.and_then(Result::ok).ok_or_else(|| wrong("usage"))?,
            answers,
            request_id: None,
        })
    }
}
