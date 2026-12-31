//! The questions about one tool.

use agent_framework_core::Tool;
use agent_framework_core::types::{Error, JsonMap};
use serde_json::Value;

use super::argument::{Place, PlannedArgument};
use super::schema::{NOTES, refuse_others};
use super::{Budget, MOST_ARGUMENTS, Refusal, Unfit};
use crate::{Questions, SystemOneResponse};

const ROOT_KEYS: [&str; 5] = [
    "$defs",
    "additionalProperties",
    "properties",
    "required",
    "type",
];

/// A tool that fits.
pub(super) struct PlannedTool {
    pub(super) name: String,
    pub(super) description: String,
    /// The label for the question which tool the model wants.
    pub(super) label: String,
    pub(super) questions: Questions,
    arguments: Vec<PlannedArgument>,
}

impl PlannedTool {
    pub(super) fn new(
        tool: &Tool,
        index: usize,
        previous: &[JsonMap],
        budget: &mut Budget,
    ) -> Result<Self, Refusal> {
        let empty = JsonMap::new();
        let schema = match tool.spec().parameters.as_ref() {
            Value::Null => &empty,
            Value::Object(schema) => schema,
            _ => return Err("the top-level input schema must be an object".into()),
        };
        refuse_others(schema, &[&NOTES, &ROOT_KEYS], "root-level")?;
        if schema.get("type").is_some_and(|name| name != "object") {
            return Err("the top-level input schema must be an object".into());
        }
        let properties = match schema.get("properties") {
            None | Some(Value::Null) => &empty,
            Some(Value::Object(properties)) => properties,
            Some(_) => return Err("the input schema properties must be an object".into()),
        };
        if properties.len() > MOST_ARGUMENTS {
            let text = format!(
                "the input schema defines {} properties; the supported maximum is {MOST_ARGUMENTS}",
                properties.len()
            );
            return Err(text.into());
        }
        let required = required(schema, properties)?;
        let mut planned = Self {
            name: tool.name().to_owned(),
            description: tool.spec().description.clone(),
            label: format!("t{index}"),
            questions: Questions::new(),
            arguments: Vec::new(),
        };
        for (at, (name, property)) in properties.iter().enumerate() {
            let is_required = required.contains(&name.as_str());
            let Value::Object(property) = property else {
                return Err(format!("argument '{name}' has an invalid schema").into());
            };
            let values = previous.iter().filter_map(|call| call.get(name));
            let place = Place {
                tool: tool.name(),
                root: schema,
                name,
                is_required,
                prefix: format!("{}.t{index}.a{at}", super::PREFIX),
                previous: values.cloned().collect(),
            };
            let argument = place.plan(property, &mut planned.questions, budget);
            let argument = argument.map_err(|refusal| match refusal {
                Refusal::Tool(Unfit(reason)) => {
                    let kind = if is_required { "required" } else { "optional" };
                    format!("{kind} argument '{name}': {reason}").into()
                }
                request @ Refusal::Request(_) => request,
            })?;
            planned.arguments.push(argument);
        }
        Ok(planned)
    }

    pub(super) fn read(&self, answers: &SystemOneResponse) -> Result<JsonMap, Error> {
        let mut arguments = JsonMap::new();
        for argument in &self.arguments {
            if let Some(value) = argument.read(answers)? {
                arguments.insert(argument.name.clone(), value);
            }
        }
        Ok(arguments)
    }
}

fn required<'a>(schema: &'a JsonMap, properties: &JsonMap) -> Result<Vec<&'a str>, Unfit> {
    let names = match schema.get("required") {
        None => return Ok(Vec::new()),
        Some(Value::Array(names)) => names.iter().map(Value::as_str).collect::<Option<Vec<_>>>(),
        Some(_) => None,
    };
    let names = names.ok_or("the input schema required field must be a string array")?;
    let missing = names.iter().filter(|name| !properties.contains_key(**name));
    let mut missing: Vec<_> = missing.copied().collect();
    missing.sort_unstable();
    if missing.is_empty() {
        return Ok(names);
    }
    let names = missing.join(", ");
    Err(format!("required arguments are missing from properties: {names}").into())
}
