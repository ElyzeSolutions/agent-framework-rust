//! Results of tools.

use agent_framework_core::types::{Content, ContentKind, JsonMap};
use serde_json::Value;

use super::EventWriter;
use super::flow::ToolMessage;
use super::tools::call_ended;
use crate::ids::new_id;
use crate::json::result_text;
use crate::messages::{host_fields, host_payload, model_items};
use crate::protocol::{Event, EventKind};
use crate::state::{TOOL_RESULT_DISPLAY, TOOL_RESULT_STATE, markers};

/// The two sides of a tool result: what the model reads and what the screen shows.
#[derive(Debug)]
pub(crate) struct ScreenResult {
    /// The id of the call.
    call_id: String,
    /// The text for the model.
    text: String,
    /// The text for the screen.
    shown: String,
    /// The private fields when an MCP server answered.
    host: JsonMap,
}

impl ScreenResult {
    pub(crate) fn of(content: &Content, call_id: &str) -> Self {
        let text = match &content.kind {
            ContentKind::FunctionResult(result) => {
                result.result.as_ref().map_or_else(String::new, result_text)
            }
            ContentKind::McpResult(result) => {
                let output = result.output.as_ref();
                let output = output.and_then(|output| serde_json::to_value(output).ok());
                output.as_ref().map_or_else(String::new, result_text)
            }
            _ => String::new(),
        };
        // An own text of the tool for the screen wins over the answer of the server.
        let display = markers(content, TOOL_RESULT_DISPLAY).last();
        let payload = host_payload(content).map(|payload| display.unwrap_or(payload));
        let shown = payload
            .or(display)
            .map_or_else(|| text.clone(), result_text);
        let host = payload.map_or_else(JsonMap::new, |payload| {
            host_fields(payload, model_items(content, &text))
        });
        Self {
            call_id: call_id.to_owned(),
            text,
            shown,
            host,
        }
    }

    /// The event for the screen.
    pub(crate) fn event(&self, message_id: &str) -> Event {
        Event {
            kind: EventKind::ToolCallResult {
                message_id: message_id.to_owned(),
                tool_call_id: self.call_id.clone(),
                content: self.shown.as_str().into(),
                role: Some("tool".to_owned()),
            },
            extra: self.host.clone(),
        }
    }

    /// The message for the store: `content` has the text for the model.
    pub(crate) fn message(self, id: &str) -> JsonMap {
        let mut message = JsonMap::from_iter([
            ("id".to_owned(), Value::from(id)),
            ("role".to_owned(), "tool".into()),
            ("toolCallId".to_owned(), self.call_id.into()),
            ("content".to_owned(), self.text.into()),
        ]);
        message.extend(self.host);
        message
    }
}

/// The change of the state in a tool result. A later part wins.
fn state_change(content: &Content) -> Option<JsonMap> {
    markers(content, TOOL_RESULT_STATE)
        .filter_map(Value::as_object)
        .fold(None, |all, fields| {
            let mut all = all.unwrap_or_else(JsonMap::new);
            all.extend(fields.clone());
            Some(all)
        })
}

impl EventWriter {
    pub(super) fn write_result(
        &mut self,
        content: &Content,
        call_id: &str,
        events: &mut Vec<Event>,
    ) {
        if call_id.is_empty() {
            tracing::warn!("a tool result has no call id; it is left out");
            return;
        }
        // A result after an approval belongs to a call of an earlier run. That call has its end already.
        if self.calls.end(call_id) {
            events.push(call_ended(call_id.to_owned()));
        }
        let message_id = new_id();
        let result = ScreenResult::of(content, call_id);
        events.push(result.event(&message_id));
        self.results.push(ToolMessage {
            message: result.message(&message_id),
            call: self.calls.position(call_id),
        });
        self.segments.add_results();

        let predicted = self.prediction.take_pending();
        let changed = state_change(content).filter(|fields| !fields.is_empty());
        let has_change = !predicted.is_empty() || changed.is_some();
        self.state.extend(predicted);
        self.state.extend(changed.unwrap_or_default());
        if has_change {
            events.push(self.state_event());
        }
        self.calls.set_current(None);
        events.extend(self.close_text());
    }

    /// The whole state.
    pub(crate) fn state_event(&self) -> Event {
        EventKind::StateSnapshot {
            snapshot: self.state.clone().into(),
        }
        .into()
    }

    /// Changes the state outside of a tool.
    pub(crate) fn change_state(&mut self, fields: impl IntoIterator<Item = (String, Value)>) {
        self.state.extend(fields);
    }
}
