//! The input and the outputs of a workflow.

use std::collections::BTreeSet;

use a2a::{Message as WireMessage, Part};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, Message, Result,
};
use agent_framework_workflows::{DataType, DataValue, Workflow, WorkflowData, WorkflowResult};
use serde_json::Value;

use super::invalid;
use super::modes::Modes;
use super::run::a2a_from_run;
use super::value::{A2AValue, ValueKind, a2a_to_value};

impl ValueKind {
    /// The kinds that a value of this type of a workflow can have in a part, in the order of [`ValueKind::of_schema`].
    ///
    /// A list of numbers has the same type as bytes, so it has both kinds. `Any` says nothing about the form, and the messages of the
    /// framework are not for a caller from outside, so these have no kind.
    ///
    /// ```
    /// use agent_framework_a2a::ValueKind;
    /// use agent_framework_workflows::DataType;
    ///
    /// assert_eq!(ValueKind::of_data_type(&DataType::named("string")), [ValueKind::Text]);
    /// assert_eq!(ValueKind::of_data_type(&DataType::named("order")), [ValueKind::Json]);
    /// assert_eq!(ValueKind::of_data_type(&DataType::Any), []);
    /// ```
    #[must_use]
    pub fn of_data_type(kind: &DataType) -> Vec<Self> {
        match kind {
            DataType::OneOf(members) => sorted(members.iter().flat_map(Self::of_data_type)),
            kind if is_hidden(kind) => Vec::new(),
            text if *text == String::data_type() => vec![Self::Text],
            bytes if *bytes == Vec::<u8>::data_type() => vec![Self::Bytes, Self::Json],
            _ => vec![Self::Json],
        }
    }
}

fn sorted(kinds: impl Iterator<Item = ValueKind>) -> Vec<ValueKind> {
    let unique: BTreeSet<_> = kinds.collect();
    unique.into_iter().collect()
}

/// What an agent gives to the next executor.
fn is_answer(kind: &DataType) -> bool {
    [
        AgentResponse::data_type(),
        AgentResponseUpdate::data_type(),
        Message::data_type(),
    ]
    .contains(kind)
}

/// Nobody outside may write the messages of the framework: they can say that they come from the system or from a tool.
fn is_hidden(kind: &DataType) -> bool {
    match kind {
        DataType::Any => true,
        DataType::List(item) | DataType::Map(item) => is_hidden(item),
        DataType::OneOf(members) => members.iter().any(is_hidden),
        single => is_answer(single) || *single == Content::data_type(),
    }
}

/// The type of the only input.
fn input_type(workflow: &Workflow) -> Result<DataType> {
    let types = workflow.input_types();
    match <[_; 1]>::try_from(types) {
        Ok([kind]) => Ok(kind),
        Err(types) => Err(invalid(format!(
            "A2A needs a workflow with exactly one input type of the first executor; found {}.",
            types.len()
        ))),
    }
}

fn names(kinds: &[ValueKind]) -> Vec<String> {
    kinds.iter().map(|kind| kind.mode().to_owned()).collect()
}

/// The types of parts that the workflow takes.
pub(super) fn input_modes(workflow: &Workflow) -> Result<Vec<String>> {
    let kind = input_type(workflow)?;
    let kinds = ValueKind::of_data_type(&kind);
    if kinds.is_empty() {
        return Err(unknown("input", &kind));
    }
    Ok(names(&kinds))
}

/// The types of parts that the workflow gives.
pub(super) fn output_modes(workflow: &Workflow) -> Result<Vec<String>> {
    let types = workflow.output_types();
    if types.is_empty() {
        return Err(invalid(
            "Cannot infer the A2A output modes, because the workflow declares no output types.",
        ));
    }
    let mut kinds = Vec::new();
    for kind in types {
        let found = output_kinds(&kind);
        if found.is_empty() {
            return Err(unknown("output", &kind));
        }
        kinds.extend(found);
    }
    Ok(names(&sorted(kinds.into_iter())))
}

fn output_kinds(kind: &DataType) -> Vec<ValueKind> {
    match kind {
        DataType::OneOf(members) => sorted(members.iter().flat_map(output_kinds)),
        // The answer of an agent goes out as its texts and files.
        answer if is_answer(answer) => vec![ValueKind::Text],
        kind => ValueKind::of_data_type(kind),
    }
}

fn unknown(what: &str, kind: &DataType) -> Error {
    invalid(format!(
        "Cannot infer the A2A {what} modes of the workflow type '{kind}'. Name the modes of the card."
    ))
}

/// Takes the only part of a message that fits the input of a workflow, for [`Workflow::run`].
///
/// The first executor must take exactly one type. A text goes to a `String`, bytes go to a `Vec<u8>`, and a `data` part goes to each
/// other type. With modes, each part must also be of a type that the card names.
///
/// # Errors
///
/// The workflow takes several types, or one that a part cannot have. Or no part fits, or more than one, or the first executor cannot
/// read the value.
pub fn a2a_to_workflow(
    message: &WireMessage,
    workflow: &Workflow,
    input_modes: Option<&Modes>,
) -> Result<DataValue> {
    let kind = input_type(workflow)?;
    let kinds = ValueKind::of_data_type(&kind);
    if kinds.is_empty() {
        return Err(invalid(format!(
            "Cannot convert A2A input for the workflow type '{kind}'."
        )));
    }
    let value = a2a_to_value(message, &kinds, input_modes)?.into_json();
    let value = DataValue::typed_json(kind, value);
    let start = workflow.graph().executor(workflow.start_id());
    if start.is_some_and(|start| start.can_take(&value)) {
        return Ok(value);
    }
    let kind = value.data_type();
    Err(invalid(format!(
        "The A2A input does not fit the workflow type '{kind}'."
    )))
}

/// Makes parts of the outputs of a workflow that ended.
///
/// The answers of agents go out as with [`a2a_from_run`], and each other output becomes one part. With modes, each part must be of a
/// type that the card names. An answer of an agent inside of another output goes out without its token for the provider.
///
/// # Errors
///
/// The workflow waits for an answer from outside, or an output has no form of one of the types.
pub fn a2a_from_workflow(
    result: &WorkflowResult,
    output_modes: Option<&Modes>,
) -> Result<Vec<Part>> {
    if !result.requests().is_empty() {
        return Err(invalid(
            "The workflow requires external input. The program must ask for it itself, because the A2A conversion does not go on with a \
             workflow.",
        ));
    }
    let mut parts = Vec::new();
    for value in result.output_values() {
        if let Some(answer) = exact::<AgentResponse>(value) {
            parts.extend(a2a_from_run(&answer, output_modes)?);
        } else if let Some(message) = exact::<Message>(value) {
            parts.extend(a2a_from_run(&message, output_modes)?);
        } else if let Some(update) = exact::<AgentResponseUpdate>(value) {
            parts.extend(a2a_from_run(&update, output_modes)?);
        } else {
            let value = match value.downcast_ref::<Vec<u8>>() {
                Some(bytes) => A2AValue::Bytes(bytes.clone()),
                None => public(value.to_json()?).into(),
            };
            parts.push(value.to_part(output_modes)?);
        }
    }
    Ok(parts)
}

/// The types that can have something of the provider.
const ANSWERS: [&str; 4] = [
    "agent_response",
    "agent_response_update",
    "chat_response",
    "chat_response_update",
];
/// With the token somebody could go on with the work at the provider, and the state is only for this program.
const PRIVATE: [&str; 2] = ["continuation_token", "_operation_state"];

/// The value without the private fields of the answers of agents in it, for example in a list.
fn public(mut value: Value) -> Value {
    // A value can be very deep, so this is no recursion.
    let mut open = vec![&mut value];
    while let Some(value) = open.pop() {
        match value {
            Value::Object(fields) => {
                let kind = fields.get("type").and_then(Value::as_str);
                if kind.is_some_and(|kind| ANSWERS.contains(&kind)) {
                    for name in PRIVATE {
                        fields.remove(name);
                    }
                }
                open.extend(fields.values_mut());
            }
            Value::Array(items) => open.extend(items),
            _ => {}
        }
    }
    value
}

/// Plain JSON can look like the answer of an agent, so only the type counts.
fn exact<T: WorkflowData>(value: &DataValue) -> Option<T> {
    let is_same = *value.data_type() == T::data_type();
    is_same.then(|| value.get()).flatten()
}
