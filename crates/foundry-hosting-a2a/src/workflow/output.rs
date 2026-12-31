//! The outputs of a workflow as parts.

use agent_framework_a2a::protocol::Part;
use agent_framework_a2a::{A2AValue, Modes, a2a_from_run};
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Message, Result};
use agent_framework_foundry::toolbox::ConsentOrigins;
use agent_framework_foundry_hosting::public_output;
use agent_framework_workflows::{DataValue, WorkflowData, WorkflowResult};

/// The parts of all outputs, in order.
///
/// # Errors
///
/// An output has no form of one of the types of the card, or it has a link for a consent that nobody should open.
pub(super) fn parts(result: &WorkflowResult, modes: &Modes) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    let origins = ConsentOrigins::default();
    for value in result.output_values() {
        if let Some(answer) = exact::<AgentResponse>(value) {
            parts.extend(a2a_from_run(&answer, Some(modes))?);
        } else if let Some(message) = exact::<Message>(value) {
            parts.extend(a2a_from_run(&message, Some(modes))?);
        } else if let Some(update) = exact::<AgentResponseUpdate>(value) {
            parts.extend(a2a_from_run(&update, Some(modes))?);
        } else {
            let value = match value.downcast_ref::<Vec<u8>>() {
                Some(bytes) => A2AValue::Bytes(bytes.clone()),
                // An answer of an agent can be deep inside, with a token of its provider.
                None => public_output(value, |link| origins.allows(link))?.into(),
            };
            parts.push(value.to_part(Some(modes))?);
        }
    }
    Ok(parts)
}

/// Plain JSON can look like an answer of an agent, so only the type counts.
fn exact<T: WorkflowData>(value: &DataValue) -> Option<T> {
    (*value.data_type() == T::data_type())
        .then(|| value.get())
        .flatten()
}
