//! What a client gets.

use std::collections::HashSet;

use agent_framework_types::{Content, Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{DecisionQuestion, invalid};
use crate::embedding::IntoInputs;

/// Questions about one state of the program.
///
/// ```
/// use agent_framework_core::decision::{DecisionQuestion, DecisionRequest};
/// use serde_json::json;
///
/// # fn main() -> Result<(), agent_framework_core::types::Error> {
/// let late = DecisionQuestion::binary("late", "Is the order late?");
/// let request = DecisionRequest::new([late])?.state(json!({"days": 6}))?;
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RequestJson")]
#[non_exhaustive]
pub struct DecisionRequest {
    /// The state as JSON. `Some(Value::Null)` is a state, and `None` is no state.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
    /// Texts and files that belong to the state.
    pub contents: Vec<Content>,
    questions: Vec<DecisionQuestion>,
}

/// A request as it is in JSON.
#[derive(Deserialize)]
struct RequestJson {
    #[serde(default)]
    state: Option<Value>,
    #[serde(default)]
    contents: Option<Vec<Content>>,
    questions: Vec<DecisionQuestion>,
}

impl TryFrom<RequestJson> for DecisionRequest {
    type Error = Error;

    fn try_from(json: RequestJson) -> Result<Self> {
        Ok(Self {
            state: json.state,
            contents: json.contents.unwrap_or_default(),
            ..Self::new(json.questions)?
        })
    }
}

impl DecisionRequest {
    /// Only the questions.
    ///
    /// # Errors
    ///
    /// There is no question, two questions have the same id, or a question makes no sense. See [`DecisionQuestion::check`].
    pub fn new(questions: impl IntoIterator<Item = DecisionQuestion>) -> Result<Self> {
        let questions: Vec<DecisionQuestion> = questions.into_iter().collect();
        if questions.is_empty() {
            return Err(invalid("A decision request needs a question."));
        }
        let mut ids = HashSet::new();
        for question in &questions {
            question.check()?;
            if !ids.insert(&question.id) {
                let text = format!("Two questions have the id '{}'.", question.id);
                return Err(invalid(text));
            }
        }
        Ok(Self {
            state: None,
            contents: Vec::new(),
            questions,
        })
    }

    /// Sets the state: each value that can be JSON. A text or a file for the model goes into [`contents`](Self::contents).
    ///
    /// # Errors
    ///
    /// The value cannot be JSON.
    pub fn state(mut self, state: impl Serialize) -> Result<Self> {
        self.state = Some(serde_json::to_value(state)?);
        Ok(self)
    }

    /// Sets the texts and files that belong to the state.
    #[must_use]
    pub fn contents(mut self, contents: impl IntoInputs) -> Self {
        self.contents = contents.into_inputs();
        self
    }

    /// The questions. There is one or more, and each one has its own id.
    #[must_use]
    pub fn questions(&self) -> &[DecisionQuestion] {
        &self.questions
    }
}
