//! The answer of a turn, for its caller.

use std::fmt;

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::{AgentResponse, Result};
use serde_json::Value;

/// The answer of a turn. `Debug` shows no text.
#[derive(Clone)]
#[non_exhaustive]
pub struct RunAnswer {
    /// The answer. A turn that failed is also an answer: it has an error, and `durable_status` is `error`.
    pub response: AgentResponse,
    /// The structured answer, when the request asked for one.
    pub value: Option<Value>,
    /// How many entries the conversation has after the turn. `None`: nobody read the state.
    pub message_count: Option<usize>,
}

impl RunAnswer {
    pub(crate) fn of(response: AgentResponse) -> Self {
        Self {
            response,
            value: None,
            message_count: None,
        }
    }

    /// The JSON of the framework, as an entity gives it to a caller that waits.
    pub(crate) fn to_json(&self) -> Result<Value> {
        let mut json = serde_json::to_value(&self.response)?;
        if let Some(value) = &self.value
            && let Some(json) = json.as_object_mut()
        {
            json.insert("value".to_owned(), value.clone());
        }
        Ok(json)
    }

    /// Fills the value when the caller asked for a form. `None`: the agent answered in another form.
    ///
    /// `reads_text`: the value can be in the text. The shared state says itself that an answer has no value, so nobody guesses one there.
    pub(crate) fn with_value(
        mut self,
        format: Option<&ResponseFormat>,
        reads_text: bool,
    ) -> Option<Self> {
        let is_open = self.response.user_input_requests().next().is_some();
        // An error between the texts is a part of the answer. Only the status says that there is no answer.
        let is_answer = !self
            .response
            .additional_properties
            .contains_key("durable_status");
        let wants_value = matches!(
            format,
            Some(ResponseFormat::JsonObject | ResponseFormat::JsonSchema(_))
        );
        if self.value.is_none() && wants_value && is_answer && !is_open {
            if !reads_text {
                return None;
            }
            self.value = Some(self.response.parse().ok()??);
        }
        Some(self)
    }
}

impl fmt::Debug for RunAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunAnswer")
            .field("messages", &self.response.messages.len())
            .field("has_value", &self.value.is_some())
            .finish_non_exhaustive()
    }
}
