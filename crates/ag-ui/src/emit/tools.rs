//! Calls of tools.

use agent_framework_core::types::{Arguments, FunctionCall, McpCall};

use super::EventWriter;
use crate::ids::new_id;
use crate::json::written_object;
use crate::protocol::{Event, EventKind};

impl EventWriter {
    /// Ends the calls that no result has ended. The client must run them.
    pub fn close_calls(&mut self) -> Vec<Event> {
        let open: Vec<String> = self.calls.open().map(|call| call.id.clone()).collect();
        open.into_iter()
            .filter(|id| self.calls.end(id))
            .map(call_ended)
            .collect()
    }

    pub(super) fn write_call(&mut self, call: &FunctionCall, events: &mut Vec<Event>) {
        let id = Some(call.call_id.as_str())
            .filter(|id| !id.is_empty())
            .or(self.calls.current_id())
            .map_or_else(new_id, str::to_owned);
        // Calls for the client come a second time when the run pauses. An open call does not start again.
        if !call.name.is_empty() && !self.calls.is_open(&id) {
            self.start_call(&id, &call.name, events);
        }
        self.calls.set_current(Some(&id));
        let Some(arguments) = call.arguments.as_ref().filter(|it| !it.is_empty()) else {
            return;
        };
        let delta = arguments_text(arguments);
        let position = self.calls.position(&id);
        let Some(known) = self.calls.latest_mut(&id) else {
            tracing::warn!("arguments came for a call that has not started; they are left out");
            return;
        };
        // The whole arguments again, after their pieces.
        if !known.arguments.is_empty() && known.arguments == delta {
            return;
        }
        known.arguments.push_str(&delta);
        events.push(arguments_event(&id, delta.clone()));
        if let Some(position) = position {
            events.extend(self.prediction.read(position, &known.name, &delta));
        }
    }

    pub(super) fn write_mcp_call(&mut self, call: &McpCall, events: &mut Vec<Event>) {
        let id = Some(call.call_id.clone())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(new_id);
        let name = Some(call.tool_name.as_str()).filter(|name| !name.is_empty());
        self.start_call(&id, name.unwrap_or("mcp_tool"), events);
        if let Some(arguments) = call.arguments.as_ref().filter(|it| !it.is_empty()) {
            let text = arguments_text(arguments);
            if let Some(known) = self.calls.latest_mut(&id) {
                known.arguments.push_str(&text);
            }
            events.push(arguments_event(&id, text));
        }
    }

    /// Starts a call, and gives its message a place in the snapshot.
    pub(super) fn start_call(&mut self, id: &str, name: &str, events: &mut Vec<Event>) {
        let position = self.calls.add(id, name, "");
        let open = self.text.as_ref().map(|text| text.id.as_str());
        let parent = self.segments.add_call(position, open);
        events.push(
            EventKind::ToolCallStart {
                tool_call_id: id.to_owned(),
                tool_call_name: name.to_owned(),
                parent_message_id: Some(parent),
            }
            .into(),
        );
    }
}

pub(super) fn call_ended(tool_call_id: String) -> Event {
    EventKind::ToolCallEnd { tool_call_id }.into()
}

pub(super) fn arguments_event(id: &str, delta: String) -> Event {
    EventKind::ToolCallArgs {
        tool_call_id: id.to_owned(),
        delta,
    }
    .into()
}

fn arguments_text(arguments: &Arguments) -> String {
    match arguments {
        Arguments::Text(text) => text.clone(),
        Arguments::Map(fields) => written_object(fields),
    }
}
