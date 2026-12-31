//! One event of an answer.

use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use serde::{Serialize, Serializer};
use serde_json::Value;

/// One event of an answer, with the fields of the service of OpenAI. A clone shares the data.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponseEvent {
    name: &'static str,
    data: Arc<Value>,
}

impl ResponseEvent {
    /// The type, for example `response.output_text.delta`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The JSON of the event.
    #[must_use]
    pub fn data(&self) -> &Value {
        &self.data
    }

    /// The event as a server-sent event.
    #[must_use]
    pub fn to_sse(&self) -> String {
        format!("event: {}\ndata: {}\n\n", self.name, self.data)
    }

    /// Whether the answer ends with this event.
    #[must_use]
    pub fn is_last(&self) -> bool {
        matches!(
            self.name,
            "response.completed" | "response.failed" | "response.incomplete" | "response.cancelled"
        )
    }
}

impl Serialize for ResponseEvent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.data.serialize(serializer)
    }
}

/// The events that nobody took yet, with their numbers.
#[derive(Debug, Default)]
pub(super) struct Events {
    next: u64,
    waiting: Vec<ResponseEvent>,
    /// Nobody reads the events, only the finished items count.
    pub(super) quiet: bool,
}

impl Events {
    pub(super) fn push<const N: usize>(
        &mut self,
        name: &'static str,
        fields: impl FnOnce() -> [(&'static str, Value); N],
    ) {
        if self.quiet {
            return;
        }
        let mut data = JsonMap::new();
        data.insert("type".to_owned(), Value::from(name));
        for (key, value) in fields() {
            data.insert(key.to_owned(), value);
        }
        data.insert("sequence_number".to_owned(), Value::from(self.next));
        self.next += 1;
        self.waiting.push(ResponseEvent {
            name,
            data: Arc::new(Value::Object(data)),
        });
    }

    pub(super) fn take(&mut self) -> Vec<ResponseEvent> {
        std::mem::take(&mut self.waiting)
    }
}
