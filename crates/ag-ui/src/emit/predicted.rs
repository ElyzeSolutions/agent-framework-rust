//! The end of calls that nobody answered, and the question about a change of the state.

use agent_framework_core::types::{FunctionCall, JsonMap};
use serde_json::{Value, json};

use super::tools::call_ended;
use super::{EventWriter, approval_interrupt, steps_schema};
use crate::ids::new_id;
use crate::json::written;
use crate::messages::CONFIRM;
use crate::protocol::Event;

impl EventWriter {
    /// Ends the open calls. When such a call changes the state, the person must confirm the change.
    pub(crate) fn close_calls_and_ask(&mut self) -> Vec<Event> {
        let open: Vec<(String, String, String)> = self
            .calls
            .open()
            .map(|call| (call.id.clone(), call.name.clone(), call.arguments.clone()))
            .collect();
        let mut events = Vec::new();
        for (id, name, arguments) in open {
            if !self.calls.end(&id) {
                continue;
            }
            events.push(call_ended(id.clone()));
            if !self.confirms || !self.prediction.has_tool(&name) {
                continue;
            }
            let Ok(arguments) = serde_json::from_str::<JsonMap>(&arguments) else {
                tracing::warn!(
                    "Failed to decode JSON arguments for confirm_changes tool '{name}' (tool_call_id={id}). Skipping \
                     confirmation flow - cannot display malformed arguments to user for approval."
                );
                continue;
            };
            let changes = self.prediction.values_of(&name, &arguments);
            if !changes.is_empty() {
                self.state.extend(changes);
                events.push(self.state_event());
            }
            self.confirm_change(&id, &name, arguments, &mut events);
        }
        events
    }

    fn confirm_change(
        &mut self,
        call_id: &str,
        name: &str,
        arguments: JsonMap,
        events: &mut Vec<Event>,
    ) {
        let id = new_id();
        let question = json!({
            "function_name": name,
            "function_call_id": call_id,
            "function_arguments": arguments,
            "steps": [{"description": format!("Execute {name}"), "status": "enabled"}],
        });
        self.write_whole_call(&id, CONFIRM, &written(&question), events);
        let call = FunctionCall::new(call_id, name, arguments);
        let mut interrupt = approval_interrupt(&id, &call, None);
        interrupt.insert(
            "message".to_owned(),
            format!("Approve the proposed changes from {name}?").into(),
        );
        interrupt.insert("responseSchema".to_owned(), steps_schema());
        let about = interrupt
            .get_mut("metadata")
            .and_then(|metadata| metadata.get_mut("agent_framework"));
        if let Some(Value::Object(about)) = about {
            about.insert("confirmation_tool_call_id".to_owned(), id.into());
        }
        self.add_interrupt(interrupt);
    }

    /// Did the run make a message until now?
    pub(crate) fn has_messages(&self) -> bool {
        !self.calls.all().is_empty()
            || !self.results.is_empty()
            || !self.reasoning().is_empty()
            || self.segments.has_text()
    }

    /// Is the last result one of a tool that changes the state? The screen has the change already.
    pub(crate) fn ends_with_prediction(&self) -> bool {
        let last = self.results.last().and_then(|result| result.call);
        let call = last.and_then(|call| self.calls.all().get(call));
        call.is_some_and(|call| self.prediction.has_tool(&call.name))
    }

    /// The state fields that this call sets.
    pub(crate) fn changes_of(&self, call: &FunctionCall) -> JsonMap {
        self.prediction.values_of(&call.name, &call.arguments_map())
    }
}
