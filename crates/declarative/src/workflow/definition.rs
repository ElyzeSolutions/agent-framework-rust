//! The definition of a workflow.

use std::collections::BTreeSet;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};

use super::check::kind_of;
use super::inputs;
use crate::value::{Number, Record, Value};

/// The name of a workflow without a name.
const NAME: &str = "declarative_workflow";

/// The definition of a workflow: its name, its actions, its agents and its inputs.
///
/// ```
/// use agent_framework_declarative::WorkflowDefinition;
///
/// let definition = WorkflowDefinition::from_yaml("
/// name: greeting
/// inputs:
///   name: string
/// actions:
///   - kind: SendActivity
///     activity: Hello {Workflow.Inputs.name}
/// ")?;
/// assert_eq!(definition.name(), "greeting");
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
#[derive(Clone, Debug)]
pub struct WorkflowDefinition {
    name: String,
    description: Option<String>,
    max_turns: Option<Value>,
    actions: Vec<Value>,
    agents: Vec<(String, Value)>,
    inputs: Option<Record>,
}

/// A definition that no workflow can come from.
pub(super) fn failure(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::WorkflowValidation, text)
}

impl WorkflowDefinition {
    /// Reads a YAML text.
    ///
    /// # Errors
    ///
    /// The text is no YAML, or as for [`Self::from_value`].
    pub fn from_yaml(yaml: &str) -> Result<Self> {
        let value = crate::from_yaml(yaml);
        let value =
            value.map_err(|error| failure(format!("Invalid YAML: {error}")).with_source(error))?;
        Self::from_value(&value)
    }

    /// Reads the values of a definition. The actions are in `actions` or in `trigger.actions`.
    ///
    /// # Errors
    ///
    /// The value is no map, or it has no list of actions.
    pub fn from_value(value: &Value) -> Result<Self> {
        let Value::Record(fields) = value else {
            return Err(failure("Workflow definition must be a dictionary"));
        };
        let trigger = fields.get("trigger").and_then(Value::as_record);
        let actions = fields.get("actions").or_else(|| trigger?.get("actions"));
        let Some(actions) = actions else {
            let text = "Workflow definition must have 'actions' field or 'trigger.actions' field";
            return Err(failure(text));
        };
        let Value::Table(actions) = actions else {
            return Err(failure("Workflow 'actions' must be a list"));
        };
        let named = |value: Option<&Value>| {
            let text = value?.to_text();
            (!text.is_empty()).then(|| text.into_owned())
        };
        let name = named(fields.get("name")).or_else(|| named(trigger?.get("id")));
        let agents = match fields.get("agents") {
            None | Some(Value::Blank) => Vec::new(),
            Some(Value::Record(agents)) => {
                let agents = agents.iter();
                agents
                    .map(|(name, agent)| (name.to_owned(), agent.clone()))
                    .collect()
            }
            Some(_) => return Err(failure("Workflow 'agents' must be a dictionary")),
        };
        let inputs = match fields.get("inputs") {
            None => None,
            Some(Value::Blank) => Some(Record::new()),
            Some(Value::Record(inputs)) => Some(inputs.clone()),
            Some(_) => return Err(failure("Workflow 'inputs' must be a dictionary")),
        };
        Ok(Self {
            name: name.unwrap_or_else(|| NAME.to_owned()),
            description: named(fields.get("description")),
            max_turns: fields.get("maxTurns").filter(|v| !v.is_blank()).cloned(),
            actions: actions.clone(),
            agents,
            inputs,
        })
    }

    /// The name of the workflow. Without one it is the id of the trigger.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// What the workflow is for.
    #[must_use]
    pub fn description(&self) -> Option<&str> {
        self.description.as_deref()
    }

    /// The JSON schema of the inputs, when the definition describes them.
    #[must_use]
    pub fn input_schema(&self) -> Option<JsonMap> {
        self.inputs.as_ref().map(inputs::schema)
    }

    /// The names of the agents that the definition describes itself.
    pub fn agent_names(&self) -> impl Iterator<Item = &str> {
        self.agents.iter().map(|(name, _)| name.as_str())
    }

    /// The names of the agents that the actions call. An agent whose name comes from a formula is not here.
    #[must_use]
    pub fn called_agents(&self) -> BTreeSet<&str> {
        let mut names = BTreeSet::new();
        let mut open: Vec<&Value> = self.actions.iter().collect();
        while let Some(action) = open.pop() {
            let Value::Record(fields) = action else {
                continue;
            };
            let kind = kind_of(fields);
            if kind == "InvokeAzureAgent" {
                let name = agent_name(fields).filter(|name| !name.starts_with('='));
                names.extend(name);
            }
            for branch in branches(kind, fields) {
                open.extend(branch);
            }
        }
        names
    }

    pub(super) fn actions(&self) -> &[Value] {
        &self.actions
    }

    pub(super) fn agents(&self) -> &[(String, Value)] {
        &self.agents
    }

    /// The most rounds of one run.
    pub(super) fn max_turns(&self) -> Result<Option<usize>> {
        let Some(value) = &self.max_turns else {
            return Ok(None);
        };
        let turns = value.as_number().and_then(Number::as_i64);
        let turns = turns.and_then(|turns| usize::try_from(turns).ok());
        turns.filter(|turns| *turns > 0).map(Some).ok_or_else(|| {
            let value = value.to_text();
            failure(format!(
                "Invalid max_iterations/maxTurns value: {value}. Expected a positive integer."
            ))
        })
    }
}

/// The name in `agent`, in `agent.name` or in `agentName`.
fn agent_name(action: &Record) -> Option<&str> {
    let agent = action.get("agent").or_else(|| action.get("agentName"))?;
    agent.get("name").unwrap_or(agent).as_text()
}

/// The lists of actions inside of an action. For a condition the last one is for the case that no condition is true.
pub(super) fn branches<'a>(kind: &str, action: &'a Record) -> Vec<&'a [Value]> {
    let list = |value: Option<&'a Value>| value.and_then(Value::as_table).unwrap_or_default();
    match kind {
        "If" => {
            let then = action.get("then").or_else(|| action.get("actions"));
            vec![list(then), list(action.get("else"))]
        }
        "ConditionGroup" => {
            let cases = list(action.get("conditions")).iter();
            let mut all: Vec<_> = cases.map(|case| list(case.get("actions"))).collect();
            all.push(list(action.get("elseActions")));
            all
        }
        "Foreach" => vec![list(action.get("actions"))],
        _ => Vec::new(),
    }
}
