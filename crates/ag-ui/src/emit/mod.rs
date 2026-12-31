//! From the contents of an answer to events.

mod approval;
mod flow;
mod interrupt;
mod predicted;
mod reasoning;
mod results;
mod schema;
mod snapshot;
mod text;
mod tools;

use agent_framework_core::types::{Content, ContentKind, JsonMap};
use serde_json::{Value, json};

use crate::messages::MAX_HOST_HISTORY_BYTES;
use crate::predict::{PredictState, Prediction};
use crate::protocol::{Event, EventKind};
use flow::{Calls, OpenText, Reasoning, Segments, ToolMessage};

#[cfg(feature = "workflows")]
pub(crate) use approval::is_recorded;
#[cfg(feature = "workflows")]
pub(crate) use approval::own_arguments;
pub(crate) use approval::{interrupt_id, is_hosted, is_replacement};
pub(crate) use interrupt::approval_interrupt;
pub use interrupt::{canonical_interrupt, run_finished};
pub(crate) use results::ScreenResult;
pub(crate) use schema::{approval_schema, steps_schema};
pub(crate) use snapshot::messages_event;

/// Who has the calls that wait for a yes in a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asker {
    /// The agent of this run. The server can write its record.
    Agent,
    /// An agent inside a workflow. Only this agent can write its record.
    InWorkflow,
}

/// Turns the contents of one run into events, in the order in which they come.
///
/// It knows which text, which calls and which reasoning are open, so each of them starts once and ends once. It also
/// keeps the messages of the run for the snapshot at the end.
///
/// ```
/// use agent_framework_ag_ui::EventWriter;
/// use agent_framework_core::types::Content;
///
/// let mut writer = EventWriter::new();
/// let events = writer.write(&Content::text("Hello"));
/// let names: Vec<_> = events.iter().map(|event| event.type_name()).collect();
/// assert_eq!(names, ["TEXT_MESSAGE_START", "TEXT_MESSAGE_CONTENT"]);
/// ```
#[derive(Debug)]
pub struct EventWriter {
    text: Option<OpenText>,
    calls: Calls,
    results: Vec<ToolMessage>,
    segments: Segments,
    reasoning: Reasoning,
    state: JsonMap,
    prediction: Prediction,
    interrupts: Vec<JsonMap>,
    is_waiting: bool,
    hides_text: bool,
    confirms: bool,
    asker: Asker,
    max_screen_bytes: usize,
}

impl Default for EventWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl EventWriter {
    /// A writer for a new run.
    #[must_use]
    pub fn new() -> Self {
        Self {
            text: None,
            calls: Calls::default(),
            results: Vec::new(),
            segments: Segments::default(),
            reasoning: Reasoning::default(),
            state: JsonMap::new(),
            prediction: Prediction::default(),
            interrupts: Vec::new(),
            is_waiting: false,
            hides_text: false,
            confirms: true,
            asker: Asker::Agent,
            max_screen_bytes: MAX_HOST_HISTORY_BYTES,
        }
    }

    /// The state at the start of the run.
    #[must_use]
    pub fn state_at_start(mut self, state: JsonMap) -> Self {
        self.state = state;
        self
    }

    /// Shows the state while the model still writes the arguments of a tool.
    #[must_use]
    pub fn predict(mut self, rules: impl IntoIterator<Item = PredictState>) -> Self {
        self.prediction = Prediction::new(rules);
        self
    }

    /// Asks with a call of `confirm_changes` too. Without it an approval is only an interrupt. The default is yes.
    #[must_use]
    pub fn confirm(mut self, is_on: bool) -> Self {
        self.confirms = is_on;
        self
    }

    /// Says that the agent keeps its questions itself, as a workflow does.
    pub(crate) fn of_workflow(mut self, is_on: bool) -> Self {
        if is_on {
            self.asker = Asker::InWorkflow;
        }
        self
    }

    /// Sends no text. Use it when the text is JSON for the server.
    #[must_use]
    pub fn hide_text(mut self, is_on: bool) -> Self {
        self.hides_text = is_on;
        self
    }

    /// How many bytes the answers of MCP servers can have in the snapshot. The default is 8 MiB.
    #[must_use]
    pub fn screen_limit(mut self, bytes: usize) -> Self {
        self.max_screen_bytes = bytes;
        self
    }

    /// The events for one content.
    pub fn write(&mut self, content: &Content) -> Vec<Event> {
        self.write_content(content, true)
    }

    /// The events for one content. Without `with_text` a text gives none.
    pub(crate) fn write_content(&mut self, content: &Content, with_text: bool) -> Vec<Event> {
        let mut events = Vec::new();
        if !matches!(content.kind, ContentKind::Reasoning(_)) {
            events = self.close_reasoning();
        }
        match &content.kind {
            ContentKind::Text(text) if with_text => {
                self.write_text(&text.text, content.annotations.as_deref(), &mut events);
            }
            ContentKind::FunctionCall(call) => self.write_call(call, &mut events),
            ContentKind::FunctionResult(result) => {
                self.write_result(content, &result.call_id, &mut events);
            }
            ContentKind::McpCall(call) => self.write_mcp_call(call, &mut events),
            ContentKind::McpResult(result) => {
                self.write_result(content, &result.call_id, &mut events);
            }
            ContentKind::ApprovalRequest(request) => {
                self.write_approval(content, request, &mut events);
            }
            ContentKind::Usage(usage) => {
                let counts = serde_json::to_value(&usage.usage_details).unwrap_or_default();
                events.push(custom("usage", counts));
            }
            ContentKind::ConsentRequest(request) if !request.consent_link.is_empty() => {
                let link = json!({"consent_link": request.consent_link});
                events.push(custom("oauth_consent_request", link));
            }
            ContentKind::Reasoning(reasoning) => self.write_reasoning(reasoning, &mut events),
            _ => {}
        }
        events
    }

    /// Closes what is still open: the reasoning, the text, and calls without a result.
    pub fn finish(&mut self) -> Vec<Event> {
        let mut events = self.close_reasoning();
        events.extend(self.close_calls());
        events.extend(self.close_text());
        events
    }

    /// The state that the agent and the screen share.
    #[must_use]
    pub fn state(&self) -> &JsonMap {
        &self.state
    }

    /// What a person must decide before the agent can go on.
    #[must_use]
    pub fn interrupts(&self) -> &[JsonMap] {
        &self.interrupts
    }

    /// Does the run wait for a person? Then a text gives no event.
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        self.is_waiting
    }

    /// The id of the open text message.
    #[must_use]
    pub fn message_id(&self) -> Option<&str> {
        self.text.as_ref().map(|text| text.id.as_str())
    }

    /// The text that the open message has until now.
    #[must_use]
    pub fn text(&self) -> &str {
        self.text.as_ref().map_or("", |text| &text.text)
    }

    /// The id of the last call that is not answered. Arguments without an id belong to it.
    #[must_use]
    pub fn call_id(&self) -> Option<&str> {
        self.calls.current_id()
    }

    /// The calls of this run as the snapshot shows them.
    #[must_use]
    pub fn calls(&self) -> Vec<Value> {
        self.calls.all().iter().map(flow::Call::to_json).collect()
    }

    /// The ids of the calls that have no end yet.
    #[must_use]
    pub fn open_calls(&self) -> Vec<&str> {
        self.calls.open().map(|call| call.id.as_str()).collect()
    }

    /// The name of the tool of the last call with this id.
    #[must_use]
    pub fn tool_name(&self, call_id: &str) -> Option<&str> {
        let call = self.calls.latest(call_id)?;
        Some(call.name.as_str()).filter(|name| !name.is_empty())
    }

    /// The results of tools in this run, in the form for the store.
    #[must_use]
    pub fn results(&self) -> Vec<&JsonMap> {
        self.results.iter().map(|result| &result.message).collect()
    }

    /// The reasoning of this run, as messages.
    #[must_use]
    pub fn reasoning(&self) -> Vec<JsonMap> {
        self.reasoning.messages().collect()
    }
}

/// An event that the two sides agreed on.
pub(crate) fn custom(name: &str, value: impl Into<Value>) -> Event {
    EventKind::Custom {
        name: name.to_owned(),
        value: value.into(),
    }
    .into()
}
