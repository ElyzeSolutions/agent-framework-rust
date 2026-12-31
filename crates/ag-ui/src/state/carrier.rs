//! State inside of contents: from the client to the server, and from a tool to the screen.

use agent_framework_core::types::{Content, ContentKind, JsonMap};
use agent_framework_core::{IntoToolOutput, ToolError};
use serde_json::Value;

use crate::json::{result_text, written_object};

/// Marks a content that has the state of a request.
pub const STATE_CARRIER: &str = "__ag_ui_state_carrier__";
/// The property of a tool result with a change of the state.
pub const TOOL_RESULT_STATE: &str = "__ag_ui_tool_result_state__";
/// The property of a tool result with a text for the screen.
pub const TOOL_RESULT_DISPLAY: &str = "__ag_ui_tool_result_display__";

/// A content that takes state to the server.
///
/// Put it alone into a message of the user. [`AgUiChatClient`](crate::AgUiChatClient) sends it as the state of the
/// request, not as a message. The newest one counts.
#[must_use]
pub fn state_carrier(state: &JsonMap) -> Content {
    Content::data(written_object(state), "application/json").with_property(STATE_CARRIER, true)
}

/// Starts the answer of a tool that changes the state or that has an own text for the screen.
///
/// ```
/// use agent_framework_ag_ui::state_update;
/// use serde_json::json;
///
/// let answer = state_update("It is sunny in Bern.")
///     .state([("city", json!("Bern"))])
///     .show(json!({"component": "weather-card"}))
///     .into_content();
/// assert_eq!(answer.as_text(), Some("It is sunny in Bern."));
/// ```
pub fn state_update(text: impl Into<String>) -> StateUpdate {
    StateUpdate {
        text: text.into(),
        state: None,
        shown: None,
    }
}

/// The answer of a tool. See [`state_update`].
#[derive(Debug, Clone, PartialEq)]
pub struct StateUpdate {
    text: String,
    state: Option<JsonMap>,
    shown: Option<Value>,
}

impl StateUpdate {
    /// These fields go into the state after the tool ran. An object inside is replaced, not joined.
    #[must_use]
    pub fn state<K: Into<String>>(mut self, fields: impl IntoIterator<Item = (K, Value)>) -> Self {
        let fields = fields.into_iter().map(|(name, value)| (name.into(), value));
        self.state.get_or_insert_default().extend(fields);
        self
    }

    /// The screen gets this in place of the text. The model still gets the text, or this when the text is empty.
    #[must_use]
    pub fn show(mut self, result: impl Into<Value>) -> Self {
        self.shown = Some(result.into());
        self
    }

    /// The answer as a content.
    #[must_use]
    pub fn into_content(self) -> Content {
        let shown = self.shown.as_ref().map(result_text);
        let text = match &shown {
            Some(shown) if self.text.is_empty() => shown.clone(),
            _ => self.text,
        };
        let mut content = Content::text(text);
        if let Some(state) = self.state {
            content = content.with_property(TOOL_RESULT_STATE, state);
        }
        if let Some(shown) = shown {
            content = content.with_property(TOOL_RESULT_DISPLAY, shown);
        }
        content
    }
}

impl From<StateUpdate> for Content {
    fn from(update: StateUpdate) -> Self {
        update.into_content()
    }
}

/// A tool can give a [`StateUpdate`] back directly.
impl IntoToolOutput for StateUpdate {
    fn into_tool_output(self) -> Result<Vec<Content>, ToolError> {
        Ok(vec![self.into_content()])
    }
}

/// The values under this key in a tool result: first the result itself, then its parts.
pub(crate) fn markers<'a>(result: &'a Content, key: &'a str) -> impl Iterator<Item = &'a Value> {
    let items = match &result.kind {
        ContentKind::FunctionResult(result) => result.items.as_deref().unwrap_or_default(),
        _ => &[],
    };
    std::iter::once(result)
        .chain(items)
        .filter_map(move |content| content.additional_properties.get(key))
}
