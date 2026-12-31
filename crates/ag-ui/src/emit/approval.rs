//! Questions to a person about a call.

use agent_framework_core::types::{ApprovalRequest, Content, FunctionCall, JsonMap};
use serde_json::{Value, json};

use super::tools::{arguments_event, call_ended};
use super::{EventWriter, approval_interrupt, custom};
use crate::ids::new_id;
use crate::json::written;
use crate::messages::CONFIRM;
use crate::protocol::Event;

/// The property of a request that replaces an earlier one. Then the id of the request counts, not the one of the call.
const IS_REPLACEMENT: &str = "_replacement_approval_request";

/// The id under which the client answers. For a tool of the server it is the id of this one call; for a tool of the model
/// service it is the id that the service gave.
pub(crate) fn interrupt_id(content: &Content, request: &ApprovalRequest) -> Option<String> {
    let call = request.function_call.as_function_call()?;
    let request_id = Some(&request.id);
    let id = if is_hosted(&request.function_call) || is_replacement(content) {
        request_id.filter(|id| !id.is_empty())
    } else {
        let ids = [call.id.as_ref(), Some(&call.call_id), request_id];
        ids.into_iter().flatten().find(|id| !id.is_empty())
    };
    id.cloned()
}

/// Does this request replace an earlier one about the same call?
pub(crate) fn is_replacement(content: &Content) -> bool {
    content.additional_properties.get(IS_REPLACEMENT) == Some(&Value::Bool(true))
}

/// Does the model service run this call?
pub(crate) fn is_hosted(call: &Content) -> bool {
    let label = call.additional_properties.get("server_label");
    call.as_function_call().is_some_and(|call| call.hosted)
        || label
            .and_then(Value::as_str)
            .is_some_and(|label| !label.is_empty())
}

/// Takes the way out to replace all arguments at once: a person cannot write the ones of the program. Each other one can still change
/// alone.
fn without_whole_form(interrupt: &mut JsonMap) {
    let fields = interrupt
        .get_mut("responseSchema")
        .and_then(|schema| schema.get_mut("properties"));
    if let Some(fields) = fields.and_then(Value::as_object_mut) {
        fields.remove("editedArgs");
    }
}

impl EventWriter {
    pub(super) fn write_approval(
        &mut self,
        content: &Content,
        request: &ApprovalRequest,
        events: &mut Vec<Event>,
    ) {
        // An argument that the program sets has a text in place of its value, so nobody approves a value that does not go out.
        let shown = content.shown_call();
        let Some(call) = shown.as_deref().and_then(Content::as_function_call) else {
            tracing::warn!("an approval request has no call; it is left out");
            return;
        };
        let arguments = call.arguments_map();
        let mut own = arguments.clone();
        let mut has_forced = false;
        for name in content.forced_arguments() {
            own.remove(name);
            has_forced = true;
        }
        let predicted = self.prediction.values_of(&call.name, &own);
        if !predicted.is_empty() {
            self.state.extend(predicted);
            events.push(self.state_event());
        }
        if self.calls.end(&call.call_id) {
            events.push(call_ended(call.call_id.clone()));
        }
        let id = interrupt_id(content, request);
        events.push(custom(
            "function_approval_request",
            json!({
                "id": id,
                "function_call": {"call_id": call.call_id, "name": call.name, "arguments": arguments},
            }),
        ));
        if let Some(id) = id {
            // The service checks its own arguments, so nobody can change them here.
            let known = (!is_hosted(&request.function_call)).then_some(&own);
            let mut interrupt = approval_interrupt(&id, call, known);
            if has_forced {
                without_whole_form(&mut interrupt);
            }
            self.interrupts.push(interrupt);
        }
        if self.confirms {
            self.write_question(call, &arguments, events);
        }
        self.is_waiting = true;
    }

    /// The question as a call of a tool, for screens that know no interrupts.
    fn write_question(
        &mut self,
        call: &FunctionCall,
        arguments: &JsonMap,
        events: &mut Vec<Event>,
    ) {
        let question = json!({
            "function_name": call.name,
            "function_call_id": call.call_id,
            "function_arguments": arguments,
            "steps": [{"description": format!("Execute {}", call.name), "status": "enabled"}],
        });
        self.write_whole_call(&new_id(), CONFIRM, &written(&question), events);
    }

    /// Start, arguments and end of a call that the server makes itself.
    pub(crate) fn write_whole_call(
        &mut self,
        id: &str,
        name: &str,
        arguments: &str,
        events: &mut Vec<Event>,
    ) {
        self.start_call(id, name, events);
        if let Some(known) = self.calls.latest_mut(id) {
            arguments.clone_into(&mut known.arguments);
        }
        events.push(arguments_event(id, arguments.to_owned()));
        self.calls.end(id);
        events.push(call_ended(id.to_owned()));
    }

    /// Adds a question that no approval request made.
    pub(crate) fn add_interrupt(&mut self, interrupt: JsonMap) {
        self.interrupts.push(interrupt);
        self.is_waiting = true;
    }
}
