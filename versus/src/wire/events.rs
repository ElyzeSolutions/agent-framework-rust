//! The list of events of one stream.

use serde_json::Value;

/// Collects events and numbers them.
#[derive(Debug, Default)]
pub(crate) struct Stream {
    events: Vec<Value>,
}

impl Stream {
    /// Adds an event. `fields` is an object with all fields but `type` and `sequence_number`.
    pub(crate) fn push(&mut self, kind: &str, mut fields: Value) {
        if let Some(object) = fields.as_object_mut() {
            object.insert("type".to_owned(), kind.into());
            object.insert("sequence_number".to_owned(), self.events.len().into());
        }
        self.events.push(fields);
    }

    pub(crate) fn into_events(self) -> Vec<Value> {
        self.events
    }
}
