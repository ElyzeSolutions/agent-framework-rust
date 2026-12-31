//! Questions to a person about a call.

use agent_framework_core::types::{ApprovalRequest, Content, FunctionCall, JsonMap};
use serde_json::{Value, json};

use super::tools::{arguments_event, call_ended};
use super::{Asker, EventWriter, approval_interrupt, custom};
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

/// Does the agent that asked have this call in its record? Its loop gives each such call an id of its own.
///
/// It matters behind a workflow: only the agent inside can write its record.
pub(crate) fn is_recorded(call: &Content) -> bool {
    let id = call.as_function_call().and_then(|call| call.id.as_deref());
    id.is_some_and(|id| !id.is_empty())
}

/// The arguments that a person can change: all without the ones that the program sets.
pub(crate) fn own_arguments(request: &Content, arguments: &JsonMap) -> JsonMap {
    let mut own = arguments.clone();
    for name in request.forced_arguments() {
        own.remove(name);
    }
    own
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
        let own = own_arguments(content, &arguments);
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
            let is_fixed = is_hosted(&request.function_call)
                || (self.asker == Asker::InWorkflow && is_recorded(&request.function_call));
            let known = (!is_fixed).then_some(&own);
            self.interrupts.push(approval_interrupt(&id, call, known));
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
