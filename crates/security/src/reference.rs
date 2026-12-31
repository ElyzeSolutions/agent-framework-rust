//! What the model sees in the place of a hidden content.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::Label;

/// Stands for a hidden content. The model can give it to a tool, and it never sees the content.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "variable_reference")]
#[non_exhaustive]
pub struct VariableReference {
    /// The id of the content.
    pub variable_id: String,
    /// The label of the content.
    #[serde(rename = "security_label", alias = "label")]
    pub label: Label,
    /// A text of the program about the content.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The id opens the content, so it is not shown.
impl fmt::Debug for VariableReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VariableReference")
            .field("label", &self.label)
            .field("description", &self.description)
            .finish_non_exhaustive()
    }
}

impl VariableReference {
    /// The value of `type` in JSON.
    pub const TYPE: &'static str = "variable_reference";

    /// A reference without a description.
    pub fn new(variable_id: impl Into<String>, label: Label) -> Self {
        Self {
            variable_id: variable_id.into(),
            label,
            description: None,
        }
    }

    /// Sets the description. The model reads it, so it must be a text of the program.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }
}
