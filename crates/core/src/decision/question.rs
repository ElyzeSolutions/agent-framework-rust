//! What a caller asks.

use std::collections::HashSet;

use agent_framework_types::{Content, Result};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{DecisionKind, invalid, is_blank};
use crate::embedding::IntoInputs;

/// One question. [`DecisionRequest::new`](super::DecisionRequest::new) checks that it makes sense.
///
/// ```
/// use agent_framework_core::decision::DecisionQuestion;
///
/// let late = DecisionQuestion::binary("late", "Is the order late?");
/// let team = DecisionQuestion::choice("team", [("billing", "Payments"), ("support", "Defects")]);
/// let mood = DecisionQuestion::score("mood", [("bad", "Angry"), ("good", "Happy")])
///     .instructions("How does the customer feel?");
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(remote = "Self", rename_all = "camelCase")]
#[non_exhaustive]
pub struct DecisionQuestion {
    /// The name of the question. The answer has the same one.
    pub id: String,
    /// What the question is. It can be empty when the outcomes say enough.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub instructions: Vec<Content>,
    /// The possible outcomes.
    #[serde(flatten)]
    pub form: DecisionForm,
}

/// The possible outcomes of a question.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "$type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
#[non_exhaustive]
pub enum DecisionForm {
    /// Yes or no.
    Binary {
        /// When the answer is yes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        true_description: Option<Vec<Content>>,
        /// When the answer is no.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        false_description: Option<Vec<Content>>,
    },
    /// One of the candidates.
    Choice {
        /// The candidates. Their order has no meaning.
        candidates: Vec<DecisionItem>,
    },
    /// A place on a scale. 0 is the first level, and a place can be between two of them.
    Score {
        /// The levels, from the lowest one to the highest one.
        levels: Vec<DecisionItem>,
    },
}

/// A candidate of a choice, or a level of a scale.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct DecisionItem {
    /// The name that the answer uses.
    pub id: String,
    /// What it means.
    pub description: Vec<Content>,
}

impl DecisionItem {
    /// A name and what it means.
    pub fn new(id: impl Into<String>, description: impl IntoInputs) -> Self {
        Self {
            id: id.into(),
            description: description.into_inputs(),
        }
    }
}

impl<I: Into<String>, D: IntoInputs> From<(I, D)> for DecisionItem {
    fn from((id, description): (I, D)) -> Self {
        Self::new(id, description)
    }
}

impl DecisionQuestion {
    /// A question with this form, still without instructions.
    pub fn new(id: impl Into<String>, form: DecisionForm) -> Self {
        Self {
            id: id.into(),
            instructions: Vec::new(),
            form,
        }
    }

    /// Yes or no.
    pub fn binary(id: impl Into<String>, instructions: impl IntoInputs) -> Self {
        let form = DecisionForm::Binary {
            true_description: None,
            false_description: None,
        };
        Self::new(id, form).instructions(instructions)
    }

    /// Yes or no, with what each of the two means. It needs no instructions.
    pub fn either(
        id: impl Into<String>,
        when_true: impl IntoInputs,
        when_false: impl IntoInputs,
    ) -> Self {
        let form = DecisionForm::Binary {
            true_description: Some(when_true.into_inputs()),
            false_description: Some(when_false.into_inputs()),
        };
        Self::new(id, form)
    }

    /// One of these candidates.
    pub fn choice<T: Into<DecisionItem>>(
        id: impl Into<String>,
        candidates: impl IntoIterator<Item = T>,
    ) -> Self {
        let candidates = candidates.into_iter().map(Into::into).collect();
        Self::new(id, DecisionForm::Choice { candidates })
    }

    /// A place on a scale with these levels, from the lowest one to the highest one.
    pub fn score<T: Into<DecisionItem>>(
        id: impl Into<String>,
        levels: impl IntoIterator<Item = T>,
    ) -> Self {
        let levels = levels.into_iter().map(Into::into).collect();
        Self::new(id, DecisionForm::Score { levels })
    }

    /// Says what the question is. An empty text is the same as nothing.
    #[must_use]
    pub fn instructions(mut self, instructions: impl IntoInputs) -> Self {
        let instructions = instructions.into_inputs();
        self.instructions = if is_blank(&instructions) {
            Vec::new()
        } else {
            instructions
        };
        self
    }

    /// What the question asks for.
    #[must_use]
    pub fn kind(&self) -> DecisionKind {
        match self.form {
            DecisionForm::Binary { .. } => DecisionKind::Binary,
            DecisionForm::Choice { .. } => DecisionKind::Choice,
            DecisionForm::Score { .. } => DecisionKind::Score,
        }
    }

    /// Checks what no provider can answer.
    ///
    /// # Errors
    ///
    /// The question has no id, too few outcomes, two outcomes with one id, or an outcome without a description.
    pub fn check(&self) -> Result<()> {
        let id = &self.id;
        if id.trim().is_empty() {
            return Err(invalid("A question needs an id."));
        }
        match &self.form {
            DecisionForm::Binary {
                true_description,
                false_description,
            } => {
                let both = [("true", true_description), ("false", false_description)];
                for (name, description) in both {
                    if description.as_deref().is_some_and(is_blank) {
                        let text = format!("The {name} description of question '{id}' is empty.");
                        return Err(invalid(text));
                    }
                }
                let has_both = true_description.is_some() && false_description.is_some();
                if is_blank(&self.instructions) && !has_both {
                    let text = format!(
                        "Question '{id}' needs instructions, or a true and a false description."
                    );
                    return Err(invalid(text));
                }
                Ok(())
            }
            DecisionForm::Choice { candidates } => check_items(id, "candidate", 1, candidates),
            DecisionForm::Score { levels } => check_items(id, "level", 2, levels),
        }
    }
}

fn check_items(question: &str, name: &str, least: usize, items: &[DecisionItem]) -> Result<()> {
    if items.len() < least {
        let text = format!("Question '{question}' needs {least} {name}(s) or more.");
        return Err(invalid(text));
    }
    let mut ids = HashSet::new();
    for item in items {
        let id = &item.id;
        if id.trim().is_empty() {
            let text = format!("A {name} of question '{question}' has no id.");
            return Err(invalid(text));
        }
        if is_blank(&item.description) {
            let text = format!("The {name} '{id}' of question '{question}' has no description.");
            return Err(invalid(text));
        }
        if !ids.insert(id) {
            let text = format!("Question '{question}' has the {name} '{id}' two times.");
            return Err(invalid(text));
        }
    }
    Ok(())
}

impl Serialize for DecisionQuestion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Self::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for DecisionQuestion {
    fn deserialize<D: Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        let question = Self::deserialize(source)?;
        question.check().map_err(D::Error::custom)?;
        Ok(question)
    }
}
