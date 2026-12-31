//! The writer of events, from JSON to JSON.

use agent_framework_ag_ui::{Event, EventWriter, PredictState};
use serde_json::{Value, json};

use super::contents::content;
use super::messages::as_json;
use super::values::{items, object, objects, text};

/// Rules as Python writes them: `{key: {"tool": .., "tool_argument": ..}}`.
pub fn rules_of(config: &Value) -> Vec<PredictState> {
    let rule = |(key, rule): (&String, &Value)| {
        PredictState::new(key, text(&rule["tool"]), text(&rule["tool_argument"]))
    };
    config.as_object().unwrap().iter().map(rule).collect()
}

/// `FlowState`
#[derive(Default)]
pub struct Flow(pub EventWriter);

impl Flow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_state(state: &Value) -> Self {
        Self(EventWriter::new().state_at_start(object(state)))
    }

    pub fn predict(self, rules: &Value) -> Self {
        Self(self.0.predict(rules_of(rules)))
    }

    /// `_emit_content`
    pub fn emit(&mut self, value: &Value) -> Value {
        as_json(self.0.write(&content(value)))
    }

    /// The events of these contents, one after the other.
    pub fn emit_all(&mut self, contents: &Value) -> Value {
        let events =
            items(contents).flat_map(|content| self.0.write(&super::contents::content(content)));
        as_json(events.collect::<Vec<Event>>())
    }

    pub fn finish(&mut self) -> Value {
        as_json(self.0.finish())
    }

    /// Opens a call as the model does.
    pub fn open(&mut self, call_id: &str, name: &str) {
        self.emit(
            &json!({"type": "function_call", "call_id": call_id, "name": name, "arguments": "{}"}),
        );
    }

    pub fn state(&self) -> Value {
        json!(self.0.state())
    }

    /// The results in the form of the store.
    pub fn results(&self) -> Value {
        as_json(self.0.results())
    }

    pub fn calls(&self) -> Value {
        as_json(self.0.calls())
    }

    pub fn open_calls(&self) -> Value {
        as_json(self.0.open_calls())
    }

    pub fn reasoning(&self) -> Value {
        as_json(self.0.reasoning())
    }

    /// `_build_messages_snapshot`
    pub fn snapshot(&self, before: &Value) -> Value {
        as_json(self.0.snapshot(objects(before)).expect("a snapshot"))
    }

    /// The messages for the store.
    pub fn messages(&self, before: &Value) -> Value {
        as_json(self.0.messages(objects(before)))
    }
}

/// The types of the events.
pub fn types(events: &Value) -> Vec<String> {
    items(events).map(|event| text(&event["type"])).collect()
}

/// The events of this type.
pub fn of_type(events: &Value, name: &str) -> Value {
    items(events)
        .filter(|event| event["type"] == name)
        .cloned()
        .collect()
}

/// This field of each place.
pub fn each(list: &Value, name: &str) -> Value {
    items(list).map(|item| item[name].clone()).collect()
}
