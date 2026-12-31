//! What travels between the scheduler and the code of a workflow.

use std::collections::BTreeMap;

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_workflows::{
    DataType, DataValue, Delivery, Workflow, WorkflowData as _, WorkflowEvent, WorkflowMessage,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::replay::Start;
use crate::invalid;
use crate::names::{
    check_executor_id, child_instance_id, public_request_id, qualify_request_id, split_request_id,
};

const VERSION_KEY: &str = "_durable_workflow_version";
const VERSION: u64 = 2;
const INPUT: &str = "input";
/// The input of a workflow inside of another one.
const INNER_INPUT: &str = "__subworkflow_input__";
/// Where this workflow stands under the outer ones.
const INNER_PLACE: &str = "__subworkflow_address__";
/// Marks the result of a workflow inside of another one.
const INNER_RESULT: &str = "__subworkflow_result__";

/// Where a run of a workflow stands. An executor reads it with `ctx.values()?.get::<WorkflowPlace>()`, for example to write a link for
/// the answer to its question.
///
/// A client knows only the outermost workflow, so all ids here lead there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct WorkflowPlace {
    /// The instance of the outermost workflow.
    #[serde(rename = "root_instance_id")]
    pub instance: String,
    /// The name of the outermost workflow.
    #[serde(rename = "root_workflow_name")]
    pub workflow: String,
    /// The steps from there to this workflow. It is empty for the outermost one.
    #[serde(rename = "request_path_prefix")]
    pub path: String,
}

impl WorkflowPlace {
    /// The id under which a client of the outermost workflow answers a request of this one. Give the id with which the executor asks.
    ///
    /// When a run asks with the same id a second time, a client sees that request as `<id>#2`, and this address does not lead there.
    /// So give each request an id of its own when you send its address to a person.
    #[must_use]
    pub fn request_id(&self, request: &str) -> String {
        format!("{}{}", self.path, public_request_id(request))
    }

    pub(super) fn inside(&self, executor: &str, ordinal: u64) -> Self {
        let step = qualify_request_id(executor, ordinal, "");
        Self {
            path: format!("{}{step}", self.path),
            ..self.clone()
        }
    }

    /// Checks that this place leads from the outermost instance over the parent to the instance. The input could say anything, but the
    /// scheduler knows the parent.
    fn check(&self, instance: &str, parent: &str) -> Result<()> {
        let wrong = || invalid("Invalid internal workflow child address.");
        let blank = |text: &String| text.trim().is_empty();
        if [&self.instance, &self.workflow, &self.path]
            .into_iter()
            .any(blank)
        {
            return Err(wrong());
        }
        let (mut above, mut rest) = (self.instance.clone(), self.path.as_str());
        loop {
            let hop = split_request_id(rest).ok_or_else(wrong)?;
            check_executor_id(hop.executor).map_err(|_| wrong())?;
            let child = child_instance_id(&above, hop.executor, hop.ordinal)?;
            if hop.request.is_empty() {
                if above == parent && child == instance {
                    return Ok(());
                }
                return Err(invalid(
                    "Internal workflow child address does not match SDK instance metadata.",
                ));
            }
            (above, rest) = (child, hop.request);
        }
    }
}

/// Marks the input of a new run with the version of this protocol.
pub(super) fn wrap(input: Value) -> Value {
    let version = (VERSION_KEY.to_owned(), json!(VERSION));
    Value::Object([version, (INPUT.to_owned(), input)].into_iter().collect())
}

fn unwrap(input: Option<&str>) -> Result<Value> {
    let input = input.map(serde_json::from_str::<Value>).transpose();
    let fields = match input {
        Ok(Some(Value::Object(fields))) if fields.len() == 2 => Some(fields),
        _ => None,
    };
    let fields = fields.filter(|fields| {
        let version = fields.get(VERSION_KEY).and_then(Value::as_u64);
        version == Some(VERSION)
    });
    fields.and_then(|mut fields| fields.remove(INPUT)).ok_or_else(|| {
        invalid(
            "This workflow start belongs to an unsupported execution protocol. Keep old workflow histories on their original \
             deployment, and start new runs with the client of this version.",
        )
    })
}

/// Removes the marks of an inner workflow from the input of a client. Only the outer workflow may set them.
pub(super) fn without_marks(mut input: Value) -> Value {
    if let Value::Object(fields) = &mut input {
        fields.remove(INNER_INPUT);
        fields.remove(INNER_PLACE);
    }
    input
}

/// The input of an inner workflow.
pub(super) fn inner_input(data: &DataValue, place: &WorkflowPlace) -> Result<Value> {
    Ok(wrap(json!({
        INNER_INPUT: serde_json::to_value(data)?,
        INNER_PLACE: place,
    })))
}

/// The input of a run.
#[derive(Debug)]
pub(super) enum Input {
    /// JSON of a client.
    Outer(Value),
    /// A message of the outer workflow.
    Inner(DataValue, WorkflowPlace),
}

impl Input {
    pub(super) fn read(start: &Start) -> Result<Self> {
        let mut input = unwrap(start.input.as_deref())?;
        let Some(fields) = input.as_object_mut() else {
            return Ok(Self::Outer(input));
        };
        let (data, place) = match (fields.remove(INNER_INPUT), fields.remove(INNER_PLACE)) {
            (None, None) => return Ok(Self::Outer(input)),
            (data, place) => (data, place),
        };
        let parent = start.parent.as_deref();
        let parent = parent.filter(|parent| !parent.trim().is_empty());
        let parent = parent.ok_or_else(|| {
            invalid("Internal workflow child input requires SDK parent instance metadata.")
        })?;
        let (Some(data), Some(place)) = (data, place) else {
            return Err(invalid(
                "Internal workflow child input requires both input and address markers.",
            ));
        };
        let place: WorkflowPlace = serde_json::from_value(place)
            .map_err(|_| invalid("Invalid internal workflow child address."))?;
        place.check(&start.instance, parent)?;
        let data = serde_json::from_value(data)
            .map_err(|_| invalid("Invalid internal workflow child input."))?;
        Ok(Self::Inner(data, place))
    }
}

/// What an inner workflow gives to the outer one.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct InnerResult {
    #[serde(rename = "__subworkflow_result__")]
    is_result: bool,
    pub(super) outputs: Vec<DataValue>,
    /// What the executors showed as progress.
    pub(super) progress: Vec<DataValue>,
    /// An executor ended the run, so the outer one ends, too.
    #[serde(rename = "halted", default, skip_serializing_if = "is_no")]
    pub(super) is_halted: bool,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives a reference")]
fn is_no(value: &bool) -> bool {
    !*value
}

impl InnerResult {
    pub(super) fn new(outputs: Vec<DataValue>, progress: Vec<DataValue>) -> Self {
        Self {
            is_result: true,
            outputs,
            progress,
            is_halted: false,
        }
    }

    pub(super) fn halted(self, is_halted: bool) -> Self {
        Self { is_halted, ..self }
    }

    /// Reads the result of a child. Another program can give plain JSON: a list has several outputs.
    pub(super) fn read(result: Option<&str>) -> Result<Self> {
        let result: Value = serde_json::from_str(result.unwrap_or("null"))
            .map_err(|_| invalid("The result of an inner workflow is not JSON."))?;
        let is_ours = result.get(INNER_RESULT) == Some(&Value::Bool(true));
        if is_ours {
            // The error of the reader can have a part of the data. So it is in no error of this file.
            return serde_json::from_value(result)
                .map_err(|_| invalid("The result of an inner workflow has a wrong form."));
        }
        let outputs = match result {
            Value::Null => Vec::new(),
            Value::Array(items) => items,
            other => vec![other],
        };
        let outputs = outputs.into_iter().map(DataValue::json).collect();
        Ok(Self::new(outputs, Vec::new()))
    }
}

/// The input of a step that runs one executor.
#[derive(Debug, Serialize, Deserialize)]
pub(super) struct StepInput {
    pub(super) delivery: Delivery,
    /// The shared state before the step.
    #[serde(default)]
    pub(super) state: JsonMap,
    /// The own state of the executor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) memory: Option<JsonMap>,
    pub(super) place: WorkflowPlace,
}

/// What an executor did in its step.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct StepOutput {
    /// `false`: the answer of the outside does not fit the question, and no handler ran.
    #[serde(default = "yes", skip_serializing_if = "Clone::clone")]
    pub(super) is_admitted: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) messages: Vec<WorkflowMessage>,
    /// Outputs, progress, questions and events of the author, in their order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) events: Vec<WorkflowEvent>,
    /// The new values of the shared state.
    #[serde(default, skip_serializing_if = "JsonMap::is_empty")]
    pub(super) changed: JsonMap,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) deleted: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) memory: Option<JsonMap>,
}

const fn yes() -> bool {
    true
}

impl StepOutput {
    pub(super) fn read(result: Option<&str>) -> Result<Self> {
        // A list would be read as the fields in their order, so an empty list would be a step that did nothing.
        let fields: Result<JsonMap, _> = serde_json::from_str(result.unwrap_or("null"));
        let output = fields.and_then(|fields| serde_json::from_value(Value::Object(fields)));
        output.map_err(|_| invalid("The result of a workflow step has a wrong form."))
    }

    /// Puts the changes into the shared state.
    pub(super) fn apply(&self, state: &mut JsonMap) {
        state.extend(self.changed.clone());
        for key in &self.deleted {
            state.remove(key);
        }
    }
}

/// True when plain JSON of the outside can be a value of this type. The types with a name of the author are left to the handler.
pub(super) fn fits(value: &Value, kind: &DataType) -> bool {
    match kind {
        DataType::Named(name) => match &**name {
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "null" => value.is_null(),
            _ => true,
        },
        DataType::List(item) => {
            let items = value.as_array();
            items.is_some_and(|items| items.iter().all(|one| fits(one, item)))
        }
        DataType::Map(item) => {
            let items = value.as_object();
            items.is_some_and(|items| items.values().all(|one| fits(one, item)))
        }
        DataType::OneOf(kinds) => kinds.iter().any(|kind| fits(value, kind)),
        // Any value, or a newer kind of type: the handler decides.
        _ => true,
    }
}

/// Reads the input of a client as the first message.
///
/// An agent gets a text or a list of texts. All other JSON is a text for it, too. Another executor gets the first of its types that
/// can hold the JSON.
pub(super) fn first_message(workflow: &Workflow, input: Value) -> Result<DataValue> {
    let id = workflow.start_id();
    let start = workflow.graph().executor(id);
    let start = start.ok_or_else(|| invalid(format!("The workflow has no executor '{id}'.")))?;
    if start.agent().is_some() {
        return Ok(match input {
            Value::Null => DataValue::new(Vec::<String>::new()),
            Value::String(text) => DataValue::new(text),
            Value::Array(items) if items.iter().all(Value::is_string) => {
                let kind = DataType::list(String::data_type());
                DataValue::typed_json(kind, items.into())
            }
            other => DataValue::new(other.to_string()),
        });
    }
    for kind in start.input_types() {
        if fits(&input, &kind) {
            let data = DataValue::typed_json(kind, input.clone());
            if start.can_take(&data) {
                return Ok(data);
            }
        }
    }
    let data = DataValue::json(input);
    if start.can_take(&data) {
        return Ok(data);
    }
    Err(invalid(format!(
        "The first executor '{id}' cannot take the input of the workflow."
    )))
}

/// The outputs of a finished run, for its client.
pub(super) fn outputs(output: Option<Value>) -> Result<Vec<DataValue>> {
    let Some(output) = output else {
        return Ok(Vec::new());
    };
    serde_json::from_value(output)
        .map_err(|_| invalid("The output of the workflow has a wrong form."))
}

/// The inner workflows that run now: executor, number, instance.
pub(super) type Inside = BTreeMap<String, BTreeMap<String, String>>;
