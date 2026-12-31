//! What a program asks.

use std::collections::BTreeMap;

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::{Error, JsonMap};
use serde_json::{Value, json};

use crate::errors::wrong_request;

/// One question. Instructions and descriptions are a text, a JSON object or a list.
#[derive(Debug, Clone, PartialEq)]
pub struct Question(JsonMap);

impl Question {
    fn of(kind: &str) -> Self {
        Self(JsonMap::from_iter([("type".to_owned(), kind.into())]))
    }

    /// A question with the answer yes or no. The answer is a number from 0 for no to 1 for yes.
    pub fn noul(instructions: impl Into<Value>) -> Self {
        Self::of("noul").with_instructions(instructions)
    }

    /// A choice between labels. A label can have a description, or `null`.
    pub fn choice<L: Into<String>, D: Into<Value>>(
        criteria: impl IntoIterator<Item = (L, D)>,
    ) -> Self {
        let criteria = criteria.into_iter();
        let criteria = criteria.map(|(label, description)| (label.into(), description.into()));
        Self::of("choice").with_criteria(criteria.collect::<JsonMap>())
    }

    /// A score. The first description belongs to 0, the next one to 1, and so on.
    pub fn score<D: Into<Value>>(criteria: impl IntoIterator<Item = D>) -> Self {
        Self::of("score").with_criteria(criteria.into_iter().map(Into::into).collect::<Vec<_>>())
    }

    /// Asks where something is in an image.
    pub fn place(instructions: impl Into<Value>) -> Self {
        Self::of("box").with_instructions(instructions)
    }

    /// A question as the service knows it. Use it for a kind that this version does not have.
    #[must_use]
    pub fn from_json(json: JsonMap) -> Self {
        Self(json)
    }

    /// Sets what the model must decide.
    #[must_use]
    pub fn with_instructions(self, instructions: impl Into<Value>) -> Self {
        self.with_field("instructions", instructions)
    }

    /// Sets the descriptions of the answers. For yes and no they have the names `true` and `false`.
    #[must_use]
    pub fn with_criteria(self, criteria: impl Into<Value>) -> Self {
        self.with_field("criteria", criteria)
    }

    fn with_field(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.0.insert(name.to_owned(), value.into());
        self
    }

    /// The question as the service gets it.
    #[must_use]
    pub fn as_json(&self) -> &JsonMap {
        &self.0
    }

    fn check(&self, name: &str) -> Result<(), Error> {
        let field = |field| self.0.get(field).filter(|value| !value.is_null());
        let is_empty = |value: &Value| match value {
            Value::Object(map) => map.is_empty(),
            Value::Array(list) => list.is_empty(),
            _ => true,
        };
        let criteria = field("criteria");
        let problem = match field("type").and_then(Value::as_str) {
            None | Some("") => "needs a type",
            Some("choice") if criteria.is_none_or(|all| !all.is_object() || is_empty(all)) => {
                "has no criteria; at least one choice is required"
            }
            Some("score") if criteria.is_none_or(|all| !all.is_array() || is_empty(all)) => {
                "has no criteria; at least one score is required"
            }
            Some("noul") if criteria.is_some_and(|all| !all.is_object()) => {
                "has criteria that are not an object"
            }
            Some("noul") if field("instructions").is_none() => {
                let mut outcomes = criteria.and_then(Value::as_object).into_iter().flatten();
                if outcomes.any(|(_, value)| !value.is_null()) {
                    return Ok(());
                }
                "has neither instructions nor criteria; at least one is required"
            }
            Some(_) => return Ok(()),
        };
        Err(wrong_request(format!("The question \"{name}\" {problem}.")))
    }
}

/// The questions of a request, each with a name. The answers have the same names.
///
/// Give them to a request as its response format:
///
/// ```
/// use agent_framework_core::ChatOptions;
/// use agent_framework_typesafe::{Question, Questions};
///
/// let city = Question::choice([("Paris", "In France"), ("Rome", "In Italy")]);
/// let options = ChatOptions {
///     response_format: Some(Questions::new().with("city", city).into()),
///     ..ChatOptions::default()
/// };
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Questions(BTreeMap<String, Question>);

impl Questions {
    /// No questions.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a question. It takes the place of one with the same name.
    #[must_use]
    pub fn with(mut self, name: impl Into<String>, question: Question) -> Self {
        self.0.insert(name.into(), question);
        self
    }

    /// The names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    /// The question with this name.
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Question> {
        self.0.get(name)
    }

    /// The number of questions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True without a question.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The questions as the service gets them.
    #[must_use]
    pub fn to_json(&self) -> JsonMap {
        let all = self.0.iter();
        all.map(|(name, question)| (name.clone(), json!(question.0)))
            .collect()
    }

    pub(crate) fn extend(&mut self, more: &Self) {
        self.0.extend(more.0.clone());
    }

    /// Reads the response format of a request. `setting` is the name for an error.
    pub(crate) fn read(format: Option<&ResponseFormat>, setting: &str) -> Result<Self, Error> {
        let wrong = || {
            let text = format!("TypeSafe {setting} must be a non-empty list of Questions.");
            wrong_request(text)
        };
        let Some(ResponseFormat::Other(all)) = format else {
            return Err(wrong());
        };
        let all = all.iter().map(|(name, question)| {
            let question = question.as_object().ok_or_else(wrong)?;
            Ok((name.clone(), Question(question.clone())))
        });
        let all = Self(all.collect::<Result<_, Error>>()?);
        all.check(setting)?;
        Ok(all)
    }

    pub(crate) fn check(&self, setting: &str) -> Result<(), Error> {
        if self.is_empty() {
            let text = format!("TypeSafe {setting} must be a non-empty list of Questions.");
            return Err(wrong_request(text));
        }
        let mut all = self.0.iter();
        all.try_for_each(|(name, question)| question.check(name))
    }
}

impl From<Questions> for ResponseFormat {
    fn from(questions: Questions) -> Self {
        Self::Other(questions.to_json())
    }
}

impl<N: Into<String>> FromIterator<(N, Question)> for Questions {
    fn from_iter<I: IntoIterator<Item = (N, Question)>>(all: I) -> Self {
        let all = all.into_iter();
        Self(
            all.map(|(name, question)| (name.into(), question))
                .collect(),
        )
    }
}
