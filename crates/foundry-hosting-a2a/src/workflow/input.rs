//! The part of a message that a workflow takes.

use agent_framework_a2a::protocol::Message;
use agent_framework_a2a::{A2AValue, Modes, ValueKind, a2a_to_value};
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_workflows::{DataType, DataValue, Workflow, WorkflowData as _};
use serde_json::Value;

const WRONG: &str = "The A2A input does not match the input type of the workflow.";

/// Why there is no input.
pub(super) enum Refusal {
    /// The program must change its workflow.
    Program(Error),
    /// The caller must change its message.
    Caller(Error),
}

/// The only part that fits the type of the first executor.
pub(super) fn input(
    workflow: &Workflow,
    message: &Message,
    modes: &Modes,
) -> Result<DataValue, Refusal> {
    let kind = input_type(workflow).map_err(Refusal::Program)?;
    let value = a2a_to_value(message, &forms(&kind), Some(modes)).map_err(Refusal::Caller)?;
    let value = match value {
        A2AValue::Text(text) => Value::String(text),
        A2AValue::Bytes(bytes) => bytes.into(),
        A2AValue::Json(value) => value,
    };
    let value = DataValue::typed_json(kind, value);
    let start = workflow.graph().executor(workflow.start_id());
    if start.is_some_and(|start| start.can_take(&value)) {
        return Ok(value);
    }
    Err(Refusal::Caller(Error::new(ErrorKind::InvalidValue, WRONG)))
}

fn input_type(workflow: &Workflow) -> Result<DataType> {
    let mut types = workflow.input_types();
    let found = types.len();
    match (types.pop(), found) {
        (Some(kind), 1) => Ok(kind),
        _ => Err(Error::new(
            ErrorKind::InvalidValue,
            format!(
                "A2A workflow hosting requires exactly one input type of the first executor; found {found}."
            ),
        )),
    }
}

/// The forms that a value of this type can have in a part.
fn forms(kind: &DataType) -> Vec<ValueKind> {
    let bytes = Vec::<u8>::data_type();
    match kind {
        DataType::Any => vec![ValueKind::Text, ValueKind::Bytes, ValueKind::Json],
        DataType::OneOf(kinds) => {
            let mut all: Vec<_> = kinds.iter().flat_map(forms).collect();
            all.sort_unstable();
            all.dedup();
            all
        }
        text if *text == String::data_type() => vec![ValueKind::Text],
        // A list of numbers has the same type, so both forms are good.
        list if *list == bytes => vec![ValueKind::Bytes, ValueKind::Json],
        _ => vec![ValueKind::Json],
    }
}
