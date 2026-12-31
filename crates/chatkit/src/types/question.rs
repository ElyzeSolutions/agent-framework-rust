//! Questions to the person, with the answers.

use serde::{Deserialize, Serialize};

use super::open::open_enum;

/// Questions that the person sees as a form.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct StructuredInputItem {
    /// Whether the person answered.
    #[serde(default)]
    pub status: StructuredInputStatus,
    /// The questions.
    pub inputs: Vec<StructuredInput>,
}

/// Whether the person answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StructuredInputStatus {
    /// Not yet.
    #[default]
    Pending,
    /// Yes.
    Answered,
    /// The person did not want to answer.
    Skipped,
}

impl StructuredInputStatus {
    /// The text in the JSON.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Answered => "answered",
            Self::Skipped => "skipped",
        }
    }
}

open_enum! {
    /// One question.
    StructuredInput {
        /// The person chooses from a list.
        MultipleChoice(MultipleChoiceInput) = "multiple_choice",
        /// The person writes a text.
        Freeform(FreeformInput) = "freeform",
    }
}

impl StructuredInput {
    /// The question and its answer. A question of an unknown type has none.
    #[must_use]
    pub fn question(&self) -> Option<(&str, Option<&StructuredInputAnswer>)> {
        match self {
            Self::MultipleChoice(input) => Some((&input.question, input.answer.as_ref())),
            Self::Freeform(input) => Some((&input.question, input.answer.as_ref())),
            Self::Unknown(_) => None,
        }
    }
}

/// A question with a list of answers.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MultipleChoiceInput {
    /// The id.
    pub id: String,
    /// The question.
    pub question: String,
    /// The answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<StructuredInputAnswer>,
    /// The list. The person can also write another answer.
    pub options: Vec<ChoiceOption>,
    /// More than one answer is possible.
    #[serde(default)]
    pub multiple: bool,
}

/// One answer of a list.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ChoiceOption {
    /// The text.
    pub value: String,
}

/// A question for a text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct FreeformInput {
    /// The id.
    pub id: String,
    /// The question.
    pub question: String,
    /// The answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<StructuredInputAnswer>,
    /// More about the question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The answer to a question.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StructuredInputAnswer {
    /// The texts.
    #[serde(default)]
    pub values: Vec<String>,
    /// The person did not want to answer.
    #[serde(default)]
    pub skipped: bool,
}
