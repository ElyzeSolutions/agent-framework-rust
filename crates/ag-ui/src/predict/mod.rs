//! The state on the screen while the model still writes the arguments of a tool.

mod reader;

use std::collections::HashMap;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::protocol::{Event, EventKind};
use crate::state::state_of_arguments;
use reader::ArgumentReader;

/// Says which argument of which tool is a field of the state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PredictState {
    /// The field of the state.
    pub state_key: String,
    /// The name of the tool.
    pub tool: String,
    /// The name of the argument. `*` or nothing stands for all arguments.
    pub tool_argument: Option<String>,
}

impl PredictState {
    /// The argument `tool_argument` of `tool` is the field `state_key`.
    pub fn new(
        state_key: impl Into<String>,
        tool: impl Into<String>,
        tool_argument: impl Into<String>,
    ) -> Self {
        Self {
            state_key: state_key.into(),
            tool: tool.into(),
            tool_argument: Some(tool_argument.into()),
        }
    }

    fn value_in(&self, arguments: &JsonMap) -> Option<Value> {
        state_of_arguments(arguments, self.tool_argument.as_deref().unwrap_or("*"))
    }
}

/// Gives the changes of the state that the arguments of the calls of a run make.
#[derive(Debug, Default)]
pub struct Prediction {
    rules: Vec<PredictState>,
    /// One reader for each call. Two calls can arrive at the same time.
    readers: HashMap<usize, ArgumentReader>,
    /// What the screen shows now.
    shown: HashMap<String, Value>,
    /// What the screen shows, but the state of the run does not have yet.
    pending: JsonMap,
}

impl Prediction {
    /// Starts with these rules.
    #[must_use]
    pub fn new(rules: impl IntoIterator<Item = PredictState>) -> Self {
        Self {
            rules: rules.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Does this tool change the state?
    #[must_use]
    pub fn has_tool(&self, tool: &str) -> bool {
        self.rules.iter().any(|rule| rule.tool == tool)
    }

    /// Reads the next piece of the arguments of a call. `call` is any number that belongs to this call only.
    pub fn read(&mut self, call: usize, tool: &str, piece: &str) -> Vec<Event> {
        if !self.has_tool(tool) {
            return Vec::new();
        }
        let reader = self.readers.entry(call).or_default();
        let arguments = reader.read(piece);
        let mut events = Vec::new();
        for rule in self.rules.iter().filter(|rule| rule.tool == tool) {
            let value = match &arguments {
                Some(arguments) => rule.value_in(arguments),
                None => reader
                    .text()
                    .filter(|(name, _)| rule.tool_argument.as_deref() == Some(*name))
                    .map(|(_, text)| text.into()),
            };
            if let Some(value) = value
                && self.shown.get(&rule.state_key) != Some(&value)
            {
                events.push(change(&rule.state_key, &value));
                self.shown.insert(rule.state_key.clone(), value.clone());
                self.pending.insert(rule.state_key.clone(), value);
            }
        }
        if arguments.is_some() {
            self.readers.remove(&call);
        }
        events
    }

    /// The fields that these complete arguments set.
    #[must_use]
    pub fn values_of(&self, tool: &str, arguments: &JsonMap) -> JsonMap {
        let rules = self.rules.iter().filter(|rule| rule.tool == tool);
        rules
            .filter(|_| !arguments.is_empty())
            .filter_map(|rule| Some((rule.state_key.clone(), rule.value_in(arguments)?)))
            .collect()
    }

    /// The changes since the last call, for the state of the run.
    pub fn take_pending(&mut self) -> JsonMap {
        std::mem::take(&mut self.pending)
    }

    /// The rules as the first event of a run shows them.
    #[must_use]
    pub fn rules(&self) -> &[PredictState] {
        &self.rules
    }
}

/// One field of the state has a new value.
fn change(key: &str, value: &Value) -> Event {
    // Two signs have a meaning in a JSON Pointer (RFC 6901).
    let key = key.replace('~', "~0").replace('/', "~1");
    let step = json!({"op": "replace", "path": format!("/{key}"), "value": value});
    EventKind::StateDelta { delta: vec![step] }.into()
}
