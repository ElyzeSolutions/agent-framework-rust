//! The saved form of the state. It has the names of the other frameworks.

use agent_framework_core::types::{JsonMap, Result};

use super::size::{Size, StateLimits};
use super::{WorkflowState, exact, path};
use crate::formula::FormulaRandom;
use crate::value::{Record, Value};

/// Where the loops keep their place. No path of an author leads here.
pub(super) const LOOPS: &str = "_declarative_loop_state";

/// Where the random numbers keep their place. It is no part of the data, so no formula can read it.
const RANDOM: &str = "_declarative_random_state";

pub(super) fn new_data(inputs: Record) -> Record {
    let id = uuid::Uuid::new_v4().to_string();
    let none = || Value::Table(Vec::new());
    let conversation = Record::new()
        .with("id", id.as_str())
        .with("messages", none());
    let system = Record::new()
        .with("ConversationId", id.as_str())
        .with("LastMessage", Record::new().with("Text", "").with("Id", ""))
        .with("LastMessageText", "")
        .with("LastMessageId", "")
        .with("conversations", Record::new().with(id, conversation));
    Record::new()
        .with(
            "Workflow",
            Record::new()
                .with("Inputs", inputs)
                .with("Outputs", Record::new()),
        )
        .with("Local", Record::new())
        .with("System", system)
        .with("Agent", Record::new())
        .with(
            "Conversation",
            Record::new()
                .with("messages", none())
                .with("history", none()),
        )
        .with("Custom", Record::new())
}

/// The size of the data in its saved form.
///
/// # Errors
///
/// The data is too large.
pub(super) fn measure(data: &Record, limits: StateLimits) -> Result<Size> {
    let mut size = limits.measure(&Value::Blank, 0)?;
    for (name, value) in saved(data) {
        size.add(Size::of(name));
        size.add(limits.measure(value, 1)?);
    }
    limits.check(size)?;
    Ok(size)
}

/// The scopes of the saved form: `Inputs` and `Outputs` have no `Workflow` around them.
fn saved(data: &Record) -> impl Iterator<Item = (&str, &Value)> {
    let workflow = data.get("Workflow").and_then(Value::as_record);
    let others = data.iter().filter(|(name, _)| *name != "Workflow");
    workflow.into_iter().flat_map(Record::iter).chain(others)
}

impl WorkflowState {
    /// The state as JSON, for a checkpoint. The allowed values are not in it.
    #[must_use]
    pub fn to_json(&self) -> JsonMap {
        let mut json: JsonMap = saved(&self.data)
            .map(|(name, value)| (name.to_owned(), exact::save(value)))
            .collect();
        json.insert(RANDOM.to_owned(), self.random.to_json().into());
        json
    }

    /// Reads the JSON of [`Self::to_json`].
    ///
    /// # Errors
    ///
    /// The state is too large, or a scope is no map.
    pub fn from_json(json: &JsonMap, limits: StateLimits) -> Result<Self> {
        let scope = |name: &str| match json.get(name) {
            None => Ok(Value::Record(Record::new())),
            Some(value @ serde_json::Value::Object(_)) => Ok(exact::load(value)),
            Some(_) => {
                let message = format!("The scope '{name}' of the saved state is no map");
                Err(path::invalid(message))
            }
        };
        let workflow = Record::new()
            .with("Inputs", scope("Inputs")?)
            .with("Outputs", scope("Outputs")?);
        let mut data = Record::new().with("Workflow", workflow);
        for name in path::SCOPES.into_iter().chain(["Custom"]) {
            data.insert(name, scope(name)?);
        }
        if let Some(loops) = json.get(LOOPS) {
            data.insert(LOOPS, exact::load(loops));
        }
        // A state of another framework has no such place.
        let random = json.get(RANDOM).and_then(FormulaRandom::from_json);
        Ok(Self::of_data(data, limits)?.formula_random(random.unwrap_or_default()))
    }
}
